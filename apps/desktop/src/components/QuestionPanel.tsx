// The AI's question with choices, in the drawer above the message box: T3
// Code's pending-question panel (MIT, see THIRD-PARTY-NOTICES.md;
// `ComposerPendingUserInputPanel.tsx`). The header row (the question's
// header, "1/3", the fold chevron, the ×), the question as markdown, and the
// options as full-width rows: a radio for one choice, a checkbox for several,
// the label, its description, the number key at the right, its preview under
// it. A typed answer goes in the message box itself (Composer.tsx), and the
// send button there says what sending does. The words and the rules are in
// lib/questions.ts; what is chosen and sent, in the store.

import { useEffect } from "react";

import { useKeyHints } from "../lib/narrow";
import { atTheComputer } from "../lib/phone";
import {
  countWords,
  DISMISS,
  firstLineOf,
  HIDE_QUESTION,
  isChosen,
  keyOf,
  PANEL_LABEL,
  progressOf,
  SHOW_QUESTION,
} from "../lib/questions";
import { chooseOption, dismissQuestion, foldQuestion, machineOf, pressQuestionKey, questionDraftOf, questionOf, useStore } from "../lib/store";
import { Markdown, MarkdownLinkProvider } from "./Markdown";
import { Icon } from "./ui";

/** Where a key goes that the panel leaves alone: a field, or a dialog, menu or list with keys of its own (T3 Code's list). */
const OWN_KEYS = '[role="dialog"], [aria-modal="true"], [role="menu"], [role="listbox"], [role="combobox"]';

function inField(target: EventTarget | null): boolean {
  if (typeof HTMLElement === "undefined" || !(target instanceof HTMLElement)) return false;
  return target.isContentEditable || target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.tagName === "SELECT";
}

function inPopup(target: EventTarget | null): boolean {
  if (typeof HTMLElement === "undefined" || !(target instanceof HTMLElement)) return false;
  return target.closest(OWN_KEYS) !== null;
}

/** T3 Code's OptionRadio: a ring, filled with a dot when chosen. */
function Radio({ checked }: { checked: boolean }) {
  return (
    <span className={`question-radio ${checked ? "question-radio-on" : ""}`} aria-hidden="true">
      {checked && <span className="question-radio-dot" />}
    </span>
  );
}

/** T3 Code's CheckboxMark: a rounded square, ticked when chosen. */
function Checkbox({ checked }: { checked: boolean }) {
  return (
    <span className={`question-check ${checked ? "question-check-on" : ""}`} aria-hidden="true">
      {checked && <Icon name="check" size={12} />}
    </span>
  );
}

/**
 * The panel for a thread's open question; nothing when none waits.
 * `answerable`: this device may answer (one that may only look sees the
 * question and its options, and `why` under them). `why`: the sentence for one
 * that may not, as the approval cards say it.
 */
export function QuestionPanel({ thread, answerable, why = null }: { thread: string; answerable: boolean; why?: string | null }) {
  const open = useStore((state) => questionOf(state, thread));
  const draft = useStore((state) => questionDraftOf(state, thread));
  const here = useStore((state) => machineOf(state, thread) === undefined);
  const workDir = useStore((state) => {
    const meta = state.threads[thread]?.meta;
    return meta ? (meta.workspace?.path ?? meta.project_dir) : "";
  });
  const canOpenFiles = here && atTheComputer();
  const baseDir = canOpenFiles && workDir !== "" ? workDir : null;
  const keyHints = useKeyHints();
  const progress = open === null ? null : progressOf(open.questions, draft);
  const question = progress?.question ?? null;
  const collapsed = question !== null && draft?.collapsed === question.id;
  const sending = draft?.sending === true;
  const listens = answerable && !collapsed && !sending && question !== null && question.options.length > 0;

  // The number keys choose, while the panel can be answered and is unfolded (T3 Code's document listener).
  useEffect(() => {
    if (!listens) return;
    const onKey = (event: KeyboardEvent) => {
      const taken = pressQuestionKey(thread, {
        key: event.key,
        ctrlKey: event.ctrlKey,
        metaKey: event.metaKey,
        altKey: event.altKey,
        repeat: event.repeat,
        defaultPrevented: event.defaultPrevented,
        inField: inField(event.target),
        inPopup: inPopup(event.target),
      });
      if (taken) event.preventDefault();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [listens, thread]);

  if (open === null || progress === null || question === null) return null;
  const count = countWords(progress);
  const header = question.header.trim();
  const choosable = answerable && !sending;
  return (
    <section className="question-panel" aria-label={PANEL_LABEL} data-question={open.id} aria-busy={sending || undefined}>
      <div className="question-head">
        <button
          type="button"
          className="question-fold"
          title={collapsed ? SHOW_QUESTION : HIDE_QUESTION}
          aria-label={collapsed ? SHOW_QUESTION : HIDE_QUESTION}
          aria-expanded={!collapsed}
          onClick={() => foldQuestion(thread)}
        >
          <span className="question-header">
            {header !== "" && <span className="question-header-text">{header}</span>}
            {collapsed && (
              <>
                {header !== "" && (
                  <span className="question-sep" aria-hidden="true">
                    ·
                  </span>
                )}
                <span className="question-folded">{firstLineOf(question.question)}</span>
              </>
            )}
          </span>
          {count !== null && <span className="question-count">{count}</span>}
          <Icon name="down" size={14} className={`question-chevron ${collapsed ? "question-chevron-folded" : ""}`} />
        </button>
        {answerable && (
          <button
            type="button"
            className="question-dismiss"
            title={DISMISS}
            aria-label={DISMISS}
            disabled={sending}
            onClick={() => void dismissQuestion(thread)}
          >
            <Icon name="x" size={14} />
          </button>
        )}
      </div>
      {!collapsed && (
        <MarkdownLinkProvider openFiles={canOpenFiles} baseDir={baseDir}>
          <div className="question-body">
          <div className="question-text">
            <Markdown text={question.question} />
          </div>
          {question.options.length > 0 && (
            <div className="question-options" role="group" aria-label={header !== "" ? header : firstLineOf(question.question)}>
              {question.options.map((option, index) => {
                const chosen = isChosen(question, progress.draft, option.label);
                const key = keyHints ? keyOf(index) : null;
                const said = option.description !== undefined && option.description.trim() !== "" && option.description !== option.label;
                return (
                  // The preview sits outside the button, as in T3 Code: it can hold links.
                  <div key={`${question.id}:${option.label}`} className="question-option-wrap">
                    <button
                      type="button"
                      className={`question-option ${chosen ? "question-option-on" : ""}`}
                      aria-pressed={chosen}
                      disabled={!choosable}
                      onClick={() => chooseOption(thread, option.label)}
                    >
                      <span className="question-mark">{question.multiple ? <Checkbox checked={chosen} /> : <Radio checked={chosen} />}</span>
                      <span className="question-option-words">
                        <span className="question-label">{option.label}</span>
                        {said && <span className="question-description">{option.description}</span>}
                      </span>
                      {key !== null && (
                        <span className="question-key">
                          <kbd>{key}</kbd>
                        </span>
                      )}
                    </button>
                    {option.preview !== undefined && (
                      <div className="question-preview">
                        <Markdown text={option.preview} />
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          )}
          </div>
        </MarkdownLinkProvider>
      )}
      {/* The engine refused the answer (or the ×): its own sentence, also while the question is folded. */}
      {draft?.refusal != null && (
        <p className="question-refusal" role="alert">
          {draft.refusal}
        </p>
      )}
      {!answerable && why !== null && <p className="approval-elsewhere question-elsewhere">{why}</p>}
    </section>
  );
}
