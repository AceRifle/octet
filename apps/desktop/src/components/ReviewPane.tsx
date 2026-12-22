// What a thread changed, beside its conversation: the list of files, the
// changes line by line, and what can be done with them (commit, push, pull
// request, merge).

import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type FormEvent,
  type KeyboardEvent,
  type ReactNode,
} from "react";

import {
  commentText,
  lineCount,
  reviewFiles,
  sideBySide,
  type DiffLine,
  type FileDiff,
  type Hunk,
  type ReviewFile,
} from "../lib/diff";
import { isImeEvent } from "../lib/ime";
import { joinPath } from "../lib/format";
import { BUSY_REASON, gitActions, type GitAction } from "../lib/gitactions";
import type { Offered } from "../lib/machines";
import { useNarrow } from "../lib/narrow";
import { dragRegion, useWindowFrame } from "../lib/windowframe";
import { atTheComputer } from "../lib/phone";
import {
  canSteps,
  chooseDiffLayout,
  chooseStep,
  loadDiff,
  openFolder,
  openPath,
  propose,
  review,
  reviewAnswer,
  reviewAtDone,
  suggests as suggestsFor,
  toast,
  useStore,
  type DiffLayout,
} from "../lib/store";
import { ACTIONS_ACT_ON_ALL, nothingInStep, stepChosen, stepLabel, stepsOffered, WHOLE_THREAD } from "../lib/steps";
import type { DiffStep, DiffView, Proposal, ThreadSnapshot } from "../lib/types";
import { NO_SUGGESTION, SUGGESTING, suggestionText } from "../lib/written";
import { BackButton } from "./Back";
import { addToMessage } from "./Composer";
import { Button, Icon, IconButton, Spinner } from "./ui";
import { MergeRefusal, PaneMergeLine, refusalShownHere } from "./WorkToMerge";

/** A file with more lines of changes than this starts closed. */
const OPEN_UP_TO = 400;
/** No steps to choose from (kept the same, so nothing is worked out again). */
const NO_STEPS: readonly DiffStep[] = [];

// ───────────────────────── loading what changed ─────────────────────────

export interface Review {
  diff: DiffView | null;
  loading: boolean;
  /** The engine's sentence, when it could not say what changed. */
  error: string | null;
  reload: () => void;
}

interface Loaded {
  thread: string;
  diff: DiffView | null;
  loading: boolean;
  error: string | null;
}

/** The last answer per thread, so coming back to a thread shows it at once. */
const lastDiff = new Map<string, DiffView>();

function known(thread: string): Loaded {
  return { thread, diff: lastDiff.get(thread) ?? null, loading: false, error: null };
}

/**
 * What the thread changed. Asked for when the pane opens, when the thread
 * goes from working to idle, and when `reload` is called. `peek`: something
 * else on screen shows a part of it (the details card), so it is asked for
 * then too.
 */
export function useReview(thread: string, busy: boolean, open: boolean, peek = false): Review {
  const [loaded, setLoaded] = useState<Loaded>(() => known(thread));
  const current = loaded.thread === thread ? loaded : known(thread);
  /** Only the newest question's answer counts. */
  const asked = useRef(0);

  const reload = useCallback(() => {
    const mine = ++asked.current;
    setLoaded((before) => ({ ...(before.thread === thread ? before : known(thread)), loading: true }));
    loadDiff(thread).then(
      (diff) => {
        lastDiff.set(thread, diff);
        if (asked.current === mine) setLoaded({ thread, diff, loading: false, error: null });
      },
      (err: unknown) => {
        lastDiff.delete(thread);
        const error = err instanceof Error ? err.message : String(err);
        if (asked.current === mine) setLoaded({ thread, diff: null, loading: false, error });
      },
    );
  }, [thread]);

  useEffect(() => {
    if (open) reload();
  }, [open, reload]);
  // (Only once per thread, unless the pane opens: the card is open on most threads.)
  useEffect(() => {
    if (peek && !open && !lastDiff.has(thread)) reload();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [peek, reload]);

  const before = useRef({ thread, busy });
  useEffect(() => {
    const finished = before.current.thread === thread && before.current.busy && !busy;
    before.current = { thread, busy };
    // With the pane closed, only keep a number that is already shown up to date.
    if (finished && (open || peek || lastDiff.has(thread))) reload();
  }, [thread, busy, open, peek, reload]);

  return { diff: current.diff, loading: current.loading, error: current.error, reload };
}

// ───────────────────────── words ─────────────────────────

const STATUS_WORD: Record<string, string> = {
  added: "added",
  modified: "changed",
  deleted: "deleted",
  renamed: "renamed",
};

function StatusTag({ status }: { status: string }) {
  const known = status in STATUS_WORD;
  return <span className={`file-status ${known ? `file-status-${status}` : ""}`}>{STATUS_WORD[status] ?? status}</span>;
}

function Counts({ file }: { file: FileDiff | null }) {
  if (file === null || (file.added === 0 && file.removed === 0)) return null;
  return (
    <span className="file-counts" aria-label={`${file.added} lines added, ${file.removed} lines removed`}>
      <span className="count-added">+{file.added}</span>
      <span className="count-removed">−{file.removed}</span>
    </span>
  );
}

function plural(count: number, one: string, many: string): string {
  return `${count} ${count === 1 ? one : many}`;
}

/** Opens the file as it is now in the thread's folder. A deleted file is not there to open. */
function OpenFile({ entry, workDir }: { entry: ReviewFile; workDir: string }) {
  // Its place stays, so the numbers beside it line up with the other files'.
  if (entry.status === "deleted" || workDir === "") return <span className="file-open-none" aria-hidden="true" />;
  return (
    <IconButton
      icon="external"
      size={14}
      className="file-open"
      label="Open this file"
      aria-label={`Open this file: ${entry.path}`}
      onClick={() => void openPath(joinPath(workDir, entry.path))}
    />
  );
}

// ───────────────────────── the lines of one file ─────────────────────────

/** One row of the table: a line (inline), a pair of lines (side by side), or the start of a block. */
type Row =
  | { type: "block"; hunk: Hunk; first: boolean }
  | { type: "line"; left: DiffLine | null; right: DiffLine | null; single: DiffLine | null };

function rowsOf(file: FileDiff, layout: DiffLayout): Row[] {
  const rows: Row[] = [];
  file.hunks.forEach((hunk, index) => {
    rows.push({ type: "block", hunk, first: index === 0 });
    if (layout === "inline") {
      for (const line of hunk.lines) rows.push({ type: "line", left: null, right: null, single: line });
    } else {
      for (const pair of sideBySide(hunk)) rows.push({ type: "line", left: pair.left, right: pair.right, single: null });
    }
  });
  return rows;
}

const SIGN: Record<DiffLine["kind"], string> = { added: "+", removed: "−", context: "" };
const SIGN_WORD: Record<DiffLine["kind"], string> = { added: "added", removed: "removed", context: "" };

/** Which line a comment is about: the row it is in, and the line's number in the file. */
interface CommentAt {
  row: number;
  side: "old" | "new";
  line: number;
}

/** The line a comment on this row is about: the line as it is now, else as it was. */
function targetOf(row: Row, index: number, side?: "old" | "new"): CommentAt | null {
  if (row.type !== "line") return null;
  const line = row.single ?? (side === "old" ? row.left : (row.right ?? row.left));
  if (!line) return null;
  if (line.newLine !== null && side !== "old") return { row: index, side: "new", line: line.newLine };
  return line.oldLine !== null ? { row: index, side: "old", line: line.oldLine } : null;
}

function Code({ line }: { line: DiffLine }) {
  return (
    <>
      {line.text}
      {line.noNewline && <span className="diff-eof"> (no line break at the end of the file)</span>}
    </>
  );
}

function CommentButton({ onClick }: { onClick: () => void }) {
  return (
    // Reached with the arrow keys and Enter on the lines; not a stop of its own.
    <button type="button" className="diff-comment-button" tabIndex={-1} title="Comment on this line" aria-label="Comment on this line" onClick={onClick}>
      <Icon name="plus" size={12} />
    </button>
  );
}

function CommentForm({
  path,
  at,
  columns,
  onSubmit,
  onClose,
}: {
  path: string;
  at: CommentAt;
  columns: number;
  onSubmit: (comment: string) => void;
  onClose: () => void;
}) {
  const [text, setText] = useState("");
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (text.trim() !== "") onSubmit(text);
  };
  return (
    <tr className="diff-comment-row">
      <td colSpan={columns}>
        <form
          className="diff-comment"
          onSubmit={submit}
          onKeyDown={(event) => {
            if (isImeEvent(event) || event.key !== "Escape") return;
            event.stopPropagation();
            onClose();
          }}
        >
          <input
            className="text-input"
            autoFocus
            value={text}
            placeholder={`Comment on line ${at.line}…`}
            aria-label={`Comment on ${path}, line ${at.line}`}
            onChange={(event) => setText(event.target.value)}
            spellCheck={false}
          />
          <Button kind="primary" size="small" type="submit" disabled={text.trim() === ""}>
            Add to message
          </Button>
          <Button kind="quiet" size="small" onClick={onClose}>
            Cancel
          </Button>
        </form>
      </td>
    </tr>
  );
}

function DiffTable({ file, path, layout, thread }: { file: FileDiff; path: string; layout: DiffLayout; thread: string }) {
  const rows = useMemo(() => rowsOf(file, layout), [file, layout]);
  /** The row the arrow keys are on. */
  const [active, setActive] = useState<number | null>(null);
  const [commenting, setCommenting] = useState<CommentAt | null>(null);
  const region = useRef<HTMLDivElement>(null);

  // Rows are numbered differently in the other layout.
  useEffect(() => {
    setActive(null);
    setCommenting(null);
  }, [rows]);

  const move = (step: 1 | -1, from: number | null) => {
    let next = from === null ? (step === 1 ? 0 : rows.length - 1) : from + step;
    while (next >= 0 && next < rows.length && rows[next]!.type !== "line") next += step;
    if (next < 0 || next >= rows.length) return;
    setActive(next);
    region.current?.querySelector(`[data-row="${next}"]`)?.scrollIntoView({ block: "nearest" });
  };

  const onKey = (event: KeyboardEvent<HTMLDivElement>) => {
    // Keys typed into a comment belong to the comment.
    if (event.target !== event.currentTarget) return;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      move(event.key === "ArrowDown" ? 1 : -1, active);
    } else if (event.key === "Enter" && active !== null) {
      event.preventDefault();
      setCommenting(targetOf(rows[active]!, active));
    }
  };

  const closeComment = () => {
    setCommenting(null);
    region.current?.focus();
  };

  const addComment = (comment: string) => {
    if (commenting === null) return;
    addToMessage(thread, commentText(path, commenting.line, comment));
    closeComment();
    // The message box is out of sight when the changes fill the whole width.
    const chat = document.querySelector<HTMLElement>(".thread-chat");
    if (chat !== null && chat.offsetWidth === 0) toast("info", "Added to your message. Close the changes to send it.");
  };

  const open = (row: Row, index: number, side?: "old" | "new") => {
    setActive(index);
    setCommenting(targetOf(row, index, side));
  };

  const columns = layout === "inline" ? 4 : 6;

  return (
    <div
      className="diff-scroll"
      ref={region}
      tabIndex={0}
      role="group"
      aria-label={`Changes in ${path}. Use the up and down arrow keys to move between lines, and Enter to comment on a line.`}
      onKeyDown={onKey}
    >
      <table className={`diff diff-${layout}`}>
        {layout === "split" && (
          // Both sides share the width evenly; long lines wrap instead of pushing the other side away.
          <colgroup>
            <col className="diff-col-number" />
            <col className="diff-col-sign" />
            <col />
            <col className="diff-col-number" />
            <col className="diff-col-sign" />
            <col />
          </colgroup>
        )}
        <tbody>
          {rows.map((row, index) => {
            if (row.type === "block") {
              const { hunk } = row;
              return (
                <tr key={index} className="diff-block">
                  <td colSpan={columns}>
                    {hunk.newCount === 0 ? `Was at line ${hunk.oldStart}` : `From line ${hunk.newStart}`}
                    {hunk.section !== "" && <span className="diff-section"> · {hunk.section}</span>}
                  </td>
                </tr>
              );
            }
            const activeClass = active === index ? " diff-row-active" : "";
            const form = commenting !== null && commenting.row === index && (
              <CommentForm key={`comment-${index}`} path={path} at={commenting} columns={columns} onSubmit={addComment} onClose={closeComment} />
            );
            if (row.single) {
              const line = row.single;
              return [
                <tr key={index} data-row={index} className={`diff-line diff-${line.kind}${activeClass}`}>
                  <td className="diff-number">{line.oldLine ?? ""}</td>
                  <td className="diff-number diff-number-new">
                    {line.newLine ?? ""}
                    <CommentButton onClick={() => open(row, index)} />
                  </td>
                  <td className="diff-sign" aria-label={SIGN_WORD[line.kind] || undefined}>
                    {SIGN[line.kind]}
                  </td>
                  <td className="diff-code">
                    <Code line={line} />
                  </td>
                </tr>,
                form,
              ];
            }
            const { left, right } = row;
            // An unchanged line is the same on both sides; only a changed one is tinted.
            const leftKind = left === null ? "none" : left.kind;
            const rightKind = right === null ? "none" : right.kind;
            return [
              <tr key={index} data-row={index} className={`diff-line${activeClass}`}>
                <td className={`diff-number diff-${leftKind}`}>
                  {left?.oldLine ?? ""}
                  {left && left.kind === "removed" && <CommentButton onClick={() => open(row, index, "old")} />}
                </td>
                <td className={`diff-sign diff-${leftKind}`} aria-label={left ? SIGN_WORD[left.kind] || undefined : undefined}>
                  {left ? SIGN[left.kind] : ""}
                </td>
                <td className={`diff-code diff-${leftKind}`}>{left && <Code line={left} />}</td>
                <td className={`diff-number diff-number-new diff-${rightKind}`}>
                  {right?.newLine ?? ""}
                  {right && <CommentButton onClick={() => open(row, index, "new")} />}
                </td>
                <td className={`diff-sign diff-${rightKind}`} aria-label={right ? SIGN_WORD[right.kind] || undefined : undefined}>
                  {right ? SIGN[right.kind] : ""}
                </td>
                <td className={`diff-code diff-${rightKind}`}>{right && <Code line={right} />}</td>
              </tr>,
              form,
            ];
          })}
        </tbody>
      </table>
    </div>
  );
}

// ───────────────────────── one file ─────────────────────────

function FileSection({
  entry,
  open,
  onToggle,
  layout,
  thread,
  cutShort,
  workDir,
}: {
  entry: ReviewFile;
  open: boolean;
  onToggle: () => void;
  layout: DiffLayout;
  thread: string;
  cutShort: boolean;
  /** The folder the thread works in. */
  workDir: string;
}) {
  const file = entry.diff;
  let body: ReactNode;
  if (file === null) {
    body = (
      <p className="file-note">
        {cutShort ? "Too large to show in full: this file's changes are not shown here." : "There is nothing to show for this file."}
      </p>
    );
  } else if (file.binary) {
    body = <p className="file-note">This file is not text, so its changes cannot be shown line by line.</p>;
  } else if (file.hunks.length === 0) {
    body = (
      <p className="file-note">
        {file.truncated
          ? "Too large to show in full: this file's changes are not shown here."
          : entry.status === "renamed"
            ? "Renamed. Nothing inside the file changed."
            : "Nothing inside the file changed."}
      </p>
    );
  } else {
    body = (
      <>
        <DiffTable file={file} path={entry.path} layout={layout} thread={thread} />
        {file.truncated && <p className="file-note">Too large to show in full: the rest of this file is not shown.</p>}
      </>
    );
  }

  return (
    <section className="file" data-file={entry.path}>
      <h3 className="file-head">
        <button type="button" className="file-toggle" aria-expanded={open} onClick={onToggle}>
          <Icon name={open ? "down" : "right"} size={14} />
          <span className="file-path" title={entry.oldPath !== null ? `${entry.oldPath} → ${entry.path}` : entry.path}>
            {entry.oldPath !== null && <span className="file-path-old">{entry.oldPath} → </span>}
            {entry.path}
          </span>
          <StatusTag status={entry.status} />
          <Counts file={file} />
        </button>
        <OpenFile entry={entry} workDir={workDir} />
      </h3>
      {open && body}
    </section>
  );
}

// ───────────────────────── commit, push, pull request, merge ─────────────────────────

type Action = GitAction;

/** Asks a small model of the thread's account for the text of the box beside it; says so while it waits. */
export function SuggestButton({
  what,
  suggesting,
  disabled,
  onClick,
}: {
  what: Proposal;
  suggesting: boolean;
  disabled: boolean;
  onClick: () => void;
}) {
  return (
    <div className="review-form-buttons">
      <Button
        size="small"
        disabled={disabled || suggesting}
        title={what === "commit" ? "Let a small model of this account suggest a commit message" : "Let a small model of this account suggest a title"}
        onClick={onClick}
      >
        {suggesting ? (
          <>
            <Spinner size={11} />
            {SUGGESTING}
          </>
        ) : (
          "Suggest"
        )}
      </Button>
    </div>
  );
}

function Actions({
  thread,
  diff,
  problem,
  busy,
  reload,
}: {
  thread: ThreadSnapshot;
  diff: DiffView | null;
  /** Why there are no changes to act on, in the engine's words. */
  problem: string | null;
  busy: boolean;
  reload: () => void;
}) {
  const { meta } = thread;
  const branch = diff?.branch ?? meta.workspace?.branch ?? null;
  const ownCopy = Boolean(meta.workspace);
  /** The small form that is open under the buttons. */
  const [form, setForm] = useState<Exclude<Action, "push"> | null>(null);
  const [running, setRunning] = useState<Action | null>(null);
  const [text, setText] = useState("");
  /** Where the keyboard was before a form opened; it goes back there. */
  const cameFrom = useRef<HTMLElement | null>(null);
  const field = useRef<HTMLInputElement>(null);
  const message = useRef<HTMLTextAreaElement>(null);
  const formBox = useRef<HTMLFormElement>(null);
  /** A small model of the thread's account may suggest the text (and the switch is on). */
  const suggests = useStore((state) => suggestsFor(state, meta.id));
  const [suggesting, setSuggesting] = useState(false);
  const [noSuggestion, setNoSuggestion] = useState(false);
  /** Only the answer to the newest question counts, and only while its form is open. */
  const asked = useRef(0);

  /** The engine's refusal of a merge for a clash, said under the buttons. */
  const [refused, setRefused] = useState<string | null>(null);

  useEffect(() => {
    setForm(null);
    setRunning(null);
    setRefused(null);
  }, [meta.id]);

  useEffect(() => {
    asked.current += 1;
    setSuggesting(false);
    setNoSuggestion(false);
    if (form === "merge") formBox.current?.querySelector<HTMLElement>('button[type="submit"]')?.focus();
    else if (form === "commit") message.current?.select();
    else if (form !== null) field.current?.select();
  }, [form, meta.id]);

  const openForm = (which: Exclude<Action, "push">) => {
    if (form === which) return closeForm();
    cameFrom.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    setText(meta.title);
    setForm(which);
  };

  const suggest = async (what: "commit" | "pull_request") => {
    const mine = ++asked.current;
    setSuggesting(true);
    setNoSuggestion(false);
    const proposed = await propose(meta.id, what);
    if (asked.current !== mine) return;
    setSuggesting(false);
    const written = suggestionText(what, proposed);
    if (written === null) return setNoSuggestion(true);
    // Into the box, to be read and edited: nothing is done with it unseen.
    setText(written);
    requestAnimationFrame(() => (what === "commit" ? message.current : field.current)?.focus());
  };

  const closeForm = () => {
    setForm(null);
    cameFrom.current?.focus();
  };

  const run = async (action: Action) => {
    if (running !== null) return;
    setRunning(action);
    setRefused(null);
    let done: boolean;
    if (action === "merge") {
      // A refusal for a clash is said here, with "Let the AI sort it out" beside it.
      const answer = await reviewAnswer({ merge: { thread: meta.id } });
      done = answer.ok;
      if (answer.ok) toast("info", answer.text);
      else if (refusalShownHere(answer.text, meta.id)) {
        setRefused(answer.text);
        closeForm();
      } else toast("error", answer.text);
    } else {
      done = await review(
        action === "commit"
          ? { commit: { thread: meta.id, message: text.trim() } }
          : action === "pull_request"
            ? { pull_request: { thread: meta.id, title: text.trim() } }
            : { push: { thread: meta.id } },
      );
    }
    setRunning(null);
    if (!done) return;
    if (action !== "push") closeForm();
    if (action === "commit" || action === "merge") reload();
  };

  const mark = (action: Action) => running === action && <Spinner size={11} />;
  const choices = gitActions({ busy, running: running !== null, diff, problem, ownCopy });

  // Asked from the details card: the pane opens at that action (its form, or its button for Push).
  const atAsked = useStore((state) => (state.reviewAt?.thread === meta.id ? state.reviewAt : null));
  const buttons = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (atAsked === null) return;
    reviewAtDone();
    const choice = choices.find((entry) => entry.action === atAsked.action);
    if (choice === undefined) return;
    if (choice.asks && choice.enabled) {
      cameFrom.current = null;
      setText(meta.title);
      setForm(atAsked.action as Exclude<Action, "push">);
    } else {
      // (After the pane, which takes the keyboard as it opens.)
      requestAnimationFrame(() => buttons.current?.querySelector<HTMLElement>(`[data-action="${atAsked.action}"]`)?.focus());
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [atAsked]);

  return (
    <div className="review-actions-wrap">
      <div className="review-actions" role="group" aria-label="What to do with the changes" ref={buttons}>
        {choices.map((choice) => (
          <Button
            key={choice.action}
            size="small"
            data-action={choice.action}
            disabled={!choice.enabled}
            title={choice.title}
            aria-expanded={choice.asks ? form === choice.action : undefined}
            onClick={() => (choice.action === "push" ? void run("push") : openForm(choice.action as Exclude<Action, "push">))}
          >
            {mark(choice.action)}
            {choice.label}
          </Button>
        ))}
      </div>
      {busy && <p className="review-why">{BUSY_REASON}</p>}
      {refused !== null && <MergeRefusal thread={thread} text={refused} onDone={() => setRefused(null)} />}

      {form !== null && (
        <form
          ref={formBox}
          className="review-form"
          onSubmit={(event) => {
            event.preventDefault();
            void run(form);
          }}
          onKeyDown={(event) => {
            // Escape closes this form, not the whole pane.
            if (isImeEvent(event) || event.key !== "Escape") return;
            event.stopPropagation();
            if (running === null) closeForm();
          }}
        >
          {form === "merge" ? (
            <p className="review-form-text">
              Brings the branch <span className="mono">{branch ?? "of this thread"}</span> into your project folder.
            </p>
          ) : (
            <div className="review-form-field">
              <label className="review-form-label">
                <span className="field-label">{form === "commit" ? "Commit message" : "Pull request title"}</span>
                {form === "commit" ? (
                  // A suggested message has a first line and a few more: Enter commits, Shift+Enter starts a line.
                  <textarea
                    ref={message}
                    className="text-input review-message"
                    rows={Math.min(6, Math.max(1, text.split("\n").length))}
                    value={text}
                    disabled={running !== null || suggesting}
                    onChange={(event) => setText(event.target.value)}
                    onKeyDown={(event) => {
                      if (event.key !== "Enter" || event.shiftKey || isImeEvent(event)) return;
                      event.preventDefault();
                      formBox.current?.requestSubmit();
                    }}
                    spellCheck={false}
                  />
                ) : (
                  <input
                    ref={field}
                    className="text-input"
                    value={text}
                    disabled={running !== null || suggesting}
                    onChange={(event) => setText(event.target.value)}
                    spellCheck={false}
                  />
                )}
              </label>
              {noSuggestion && (
                <p className="review-suggest-none" role="status">
                  {NO_SUGGESTION}
                </p>
              )}
            </div>
          )}
          {suggests && form !== "merge" && (
            <SuggestButton what={form} suggesting={suggesting} disabled={running !== null} onClick={() => void suggest(form)} />
          )}
          <div className="review-form-buttons">
            <Button kind="primary" size="small" type="submit" disabled={running !== null || busy}>
              {running === form && <Spinner size={11} />}
              {form === "commit" ? "Commit" : form === "pull_request" ? "Open pull request" : "Merge"}
            </Button>
            <Button kind="quiet" size="small" disabled={running !== null} onClick={closeForm}>
              Cancel
            </Button>
          </div>
        </form>
      )}
    </div>
  );
}

// ───────────────────────── the pane ─────────────────────────

export function ReviewPane({
  thread,
  review: state,
  offered = { here: true, change: true, send: true },
  onClose,
}: {
  thread: ThreadSnapshot;
  review: Review;
  /** What can be done with the thread from here (less for one on another computer). */
  offered?: Offered;
  onClose: () => void;
}) {
  const { meta } = thread;
  const { diff, loading, error, reload } = state;
  const chosenLayout = useStore((store) => store.diffLayout);
  // In the phone layout there is no room side by side: a diff scrolls sideways instead.
  const narrowScreen = useNarrow();
  const layout = narrowScreen ? "inline" : chosenLayout;
  const busy = meta.status === "running" || meta.status === "waiting_approval";
  const files = useMemo(() => (diff ? reviewFiles(diff) : []), [diff]);
  /** Files the user opened or closed themselves; the rest follow their size. */
  const [chosen, setChosen] = useState<Readonly<Record<string, boolean>>>({});
  const pane = useRef<HTMLElement>(null);
  const body = useRef<HTMLDivElement>(null);
  const narrow = narrowScreen;
  const ownFrame = useWindowFrame().own;

  useEffect(() => setChosen({}), [meta.id]);
  // Opening the pane takes the keyboard there.
  useEffect(() => pane.current?.focus(), []);

  const isOpen = (entry: ReviewFile) => chosen[entry.path] ?? (entry.diff === null || lineCount(entry.diff) <= OPEN_UP_TO);

  const show = (path: string) => {
    setChosen((before) => ({ ...before, [path]: true }));
    // After the file has opened.
    requestAnimationFrame(() => {
      for (const section of body.current?.querySelectorAll<HTMLElement>("[data-file]") ?? []) {
        if (section.dataset.file !== path) continue;
        section.scrollIntoView({ block: "start" });
        section.querySelector<HTMLElement>(".file-toggle")?.focus({ preventScroll: true });
      }
    });
  };

  const branch = diff?.branch ?? meta.workspace?.branch ?? null;
  /** Where the thread makes its changes: its own copy, else the project folder. */
  const workDir = diff?.work_dir || meta.workspace?.path || meta.project_dir;
  /** Where a changed file is opened from; nowhere for a thread on another computer. */
  const opens = offered.here && atTheComputer();
  const openDir = opens ? workDir : "";

  // ── one step instead of the whole thread (capability `step_changes`) ──
  const capable = useStore((store) => canSteps(store, meta.id));
  const offeredSteps = stepsOffered(diff, capable);
  const steps = offeredSteps.kind === "steps" ? offeredSteps.steps : NO_STEPS;
  const shown = useStore((store) => store.stepShown[meta.id] ?? null);
  /** The step shown, while it is still one of the thread's; `null`: the whole thread. */
  const step = shown !== null ? stepChosen(steps, shown.seq) : null;
  // A step that is no longer there (the thread went back past it): the whole thread again.
  useEffect(() => {
    if (shown !== null && step === null && diff !== null) void chooseStep(meta.id, null);
  }, [shown, step, diff, meta.id]);
  // Closing the pane (or moving to another thread) goes back to the whole thread.
  useEffect(() => () => void chooseStep(meta.id, null), [meta.id]);
  // When the whole thread is looked at again, so is the step shown.
  const seenDiff = useRef(diff);
  useEffect(() => {
    if (seenDiff.current === diff) return;
    seenDiff.current = diff;
    if (step !== null) void chooseStep(meta.id, step.seq);
  }, [diff, step, meta.id]);
  const stepFiles = useMemo(() => (shown?.diff ? reviewFiles(shown.diff) : []), [shown?.diff]);

  /** What the body shows: the step chosen, else the whole thread. */
  const viewDiff = step !== null ? (shown?.diff ?? null) : diff;
  const viewError = step !== null ? (shown?.error ?? null) : error;
  const viewFiles = step !== null ? stepFiles : files;
  const added = viewFiles.reduce((sum, entry) => sum + (entry.diff?.added ?? 0), 0);
  const removed = viewFiles.reduce((sum, entry) => sum + (entry.diff?.removed ?? 0), 0);
  const nothingHere = step !== null ? nothingInStep(step.number) : "This thread has not changed any files.";

  return (
    <aside className="review" aria-label="Changes" ref={pane} tabIndex={-1}>
      {/* (In the phone layout the pane covers the thread: its head is the window's top bar then.) */}
      <header className="review-head" {...dragRegion(ownFrame && narrow)}>
        {narrow && <BackButton label="Back to the thread" />}
        <div className="review-head-text">
          <h2>Changes</h2>
          <p className="review-where">
            {branch !== null ? (
              <>
                In its own copy · branch <span className="mono">{branch}</span>
              </>
            ) : (
              "In the project folder"
            )}
            {diff !== null && files.length > 0 && <> · {diff.uncommitted === false ? "all committed" : "not committed yet"}</>}
          </p>
        </div>
        <div className="segments" role="group" aria-label="How changes are laid out" hidden={narrowScreen}>
          {(["inline", "split"] as const).map((entry) => (
            <button
              key={entry}
              type="button"
              className={`segment ${layout === entry ? "segment-selected" : ""}`}
              aria-pressed={layout === entry}
              onClick={() => chooseDiffLayout(entry)}
            >
              {entry === "inline" ? "Inline" : "Side by side"}
            </button>
          ))}
        </div>
        {/* A folder of another computer is not one this computer can open. */}
        {opens && (
          <IconButton icon="folder" label="Open folder" title={`Open the folder this thread works in: ${workDir}`} onClick={() => void openFolder(workDir)} />
        )}
        <IconButton icon="refresh" label="Look again for changes" disabled={loading} onClick={reload} />
        <IconButton icon="x" label="Close changes" className="review-close" onClick={onClose} />
      </header>

      {/* Where the thread stands against its project's branch (its own copy only); the buttons not for a device that may only look. */}
      <PaneMergeLine thread={thread} change={offered.change} reload={reload} />
      {/* Committing, pushing and merging change something: not offered to a device that may only look. */}
      {offered.change && <Actions thread={thread} diff={diff} problem={error} busy={busy} reload={reload} />}
      {offered.change && step !== null && <p className="review-why review-step-note">{ACTIONS_ACT_ON_ALL}</p>}

      {offeredSteps.kind === "steps" && (
        <div className="review-steps">
          <label className="review-steps-label" htmlFor={`steps-${meta.id}`}>
            Show
          </label>
          <select
            id={`steps-${meta.id}`}
            className="review-steps-choice"
            value={step === null ? "" : String(step.seq)}
            onChange={(event) => void chooseStep(meta.id, event.target.value === "" ? null : Number(event.target.value))}
          >
            <option value="">{WHOLE_THREAD}</option>
            {steps.map((entry) => (
              <option key={entry.seq} value={String(entry.seq)} className={entry.changed ? undefined : "review-step-empty"}>
                {stepLabel(entry)}
              </option>
            ))}
          </select>
        </div>
      )}
      {offeredSteps.kind === "no_steps" && <p className="review-why review-no-steps">{offeredSteps.text}</p>}

      <div className="review-body" ref={body}>
        {viewError !== null ? (
          <div className="review-state review-state-problem" role="alert">
            <Icon name="alert" size={18} />
            <p>{viewError}</p>
            <Button size="small" icon="refresh" onClick={reload}>
              Try again
            </Button>
          </div>
        ) : step !== null && !step.changed ? (
          <div className="review-state">
            <p>{nothingHere}</p>
          </div>
        ) : viewDiff === null ? (
          <div className="review-state" role="status">
            <Spinner /> <p>Looking at what changed…</p>
          </div>
        ) : viewFiles.length === 0 ? (
          <div className="review-state">
            <p>{nothingHere}</p>
          </div>
        ) : (
          <>
            {viewDiff.truncated === true && (
              <p className="review-notice">
                <Icon name="info" size={15} />
                <span>Too large to show in full. Every changed file is listed; some of the changes themselves are left out.</span>
              </p>
            )}
            <div className="review-summary">
              <span>
                {plural(viewFiles.length, "file", "files")} changed{step !== null && <> in step {step.number}</>}
              </span>
              {(added > 0 || removed > 0) && (
                <span className="file-counts">
                  <span className="count-added">+{added}</span>
                  <span className="count-removed">−{removed}</span>
                </span>
              )}
              {loading && <Spinner size={11} />}
            </div>
            <ul className="file-list" aria-label="Changed files">
              {viewFiles.map((entry) => (
                <li key={entry.path}>
                  <button type="button" className="file-row" title={`Show the changes in ${entry.path}`} onClick={() => show(entry.path)}>
                    <StatusTag status={entry.status} />
                    <span className="file-path">{entry.path}</span>
                    <Counts file={entry.diff} />
                  </button>
                  <OpenFile entry={entry} workDir={openDir} />
                </li>
              ))}
            </ul>
            {viewFiles.map((entry) => (
              <FileSection
                key={entry.path}
                entry={entry}
                open={isOpen(entry)}
                onToggle={() => setChosen((before) => ({ ...before, [entry.path]: !isOpen(entry) }))}
                layout={layout}
                thread={meta.id}
                cutShort={viewDiff.truncated === true}
                workDir={openDir}
              />
            ))}
          </>
        )}
      </div>
    </aside>
  );
}
