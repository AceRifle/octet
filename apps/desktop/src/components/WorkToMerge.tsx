// A project's threads merged together (capability `project_merge`): the
// "Work to merge" section of a project's page, and the line a thread's
// Changes pane shows above its actions. A thread's row says its state as
// T3 Code's pull request row says "Has conflicts" with its "Resolve
// conflicts" button (apps/web/src/components/chat/ThreadDetailsPrRow.tsx and
// pullRequest/PullRequestDetailActions.tsx, MIT, see THIRD-PARTY-NOTICES.md),
// in Octet's words. lib/projectwork.ts has the words and the states; the
// store asks the engine and keeps what it said.

import { useEffect, useMemo, useRef, useState } from "react";

import { isImeEvent } from "../lib/ime";

import {
  ACTION_LABEL,
  branchOf,
  CHECK_LABEL,
  CHECK_MAX,
  CHECK_PLACEHOLDER,
  checkWords,
  folderUncommitted,
  inGit,
  isClashRefusal,
  MERGE_ALL,
  mergedHead,
  MERGING,
  offersMergeAll,
  paneLine,
  pushLabel,
  rowActions,
  rowsOf,
  SECTION_TITLE,
  SORT_IT_OUT,
  standing,
  stateWords,
  threadState,
  type Row,
  type RowAction,
  type Said,
  type SaidLine,
} from "../lib/projectwork";
import {
  askUndoCombining,
  changesProjects,
  commitAndMerge,
  getState,
  githubLabelOf,
  hasGithub,
  loadProjectWork,
  mergeAll,
  mergeInSection,
  mergesProjects,
  mergeThreadNow,
  openHit,
  projectCheckOf,
  projectRunOf,
  projectSaidOf,
  projectWorkOf,
  projectsOn,
  propose,
  pullProject,
  pushProject,
  setProjectCheck,
  sortOutInSection,
  sortOutThread,
  suggests as suggestsFor,
  threadBusy,
  threadTitleOf,
  undoInSection,
  updateInSection,
  updateThread,
  useStore,
  type ProjectRun,
} from "../lib/store";
import { PULL, pullOf, pushTitle } from "../lib/github";
import { projectIn } from "../lib/projectpages";
import type { ThreadSnapshot } from "../lib/types";
import { NO_SUGGESTION, suggestionText } from "../lib/written";
import { SuggestButton } from "./ReviewPane";
import { Button, Icon, Spinner } from "./ui";

/** The engine's capabilities of a computer (`null`: this one), so the work is asked for again when they change. */
function useCapabilities(machine: string | null): readonly string[] | null {
  return useStore((state) => (machine === null ? state.capabilities : (state.machines[machine]?.capabilities ?? null)));
}

// ───────────────────────── a project's page ─────────────────────────

/**
 * "Work to merge", between a project's Pin and its Threads: where its branch
 * stands, Merge all and Push, one row per thread with a copy of its own, and
 * the command run after merging. Not there when the folder is not in git, or
 * its engine cannot say.
 */
export function WorkSection({ dir, machine }: { dir: string; machine: string | null }) {
  const capable = useStore((state) => mergesProjects(state, machine));
  const capabilities = useCapabilities(machine);
  useEffect(() => {
    if (capable) void loadProjectWork(dir, machine);
  }, [dir, machine, capable, capabilities]);
  const work = useStore((state) => projectWorkOf(state, dir, machine));
  const change = useStore((state) => changesProjects(state, machine));
  // Its repository on GitHub and the account that pushes (capability `github_accounts`).
  const github = useStore((state) => hasGithub(state, machine));
  const project = useStore((state) => projectIn(projectsOn(state, machine), dir));
  const pushAs = useStore((state) => githubLabelOf(state, machine, project?.github_account));
  const run = useStore((state) => projectRunOf(state, dir, machine));
  const said = useStore((state) => projectSaidOf(state, dir, machine));
  const threads = useStore((state) => state.threads);
  const [mergedOpen, setMergedOpen] = useState(false);
  /** The thread whose commit message is being written ("Commit and merge"). */
  const [writing, setWriting] = useState<string | null>(null);
  const parts = useMemo(
    () => (work === undefined ? null : rowsOf(work, (thread) => threadBusy(getState(), thread))),
    // (Whether each works is the store's threads.)
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [work, threads],
  );
  if (!capable || work === undefined || parts === null || !inGit(work)) return null;

  const branch = branchOf(work);
  const busy = (thread: string) => threadBusy(getState(), thread);
  const warning = folderUncommitted(work);
  const push = pushLabel(work);
  const pull = github ? pullOf(work, project) : null;
  const waits = run !== undefined;
  const blocked = work.uncommitted > 0;
  const rowProps = { dir, machine, branch, change, run, blocked, writing, setWriting };

  return (
    <section aria-label={SECTION_TITLE}>
      <h2>{SECTION_TITLE}</h2>
      <div className="card work-card">
        <div className="work-head">
          <div className="work-standing">
            <p>{standing(work, pull === null ? [] : [pull.sentence])}</p>
            {warning !== null && <p className="work-warn">{warning}</p>}
          </div>
          {change && (offersMergeAll(work, busy) || push !== null || pull !== null) && (
            <div className="work-buttons">
              {pull !== null && (
                <Button size="small" disabled={waits} onClick={() => void pullProject(dir, machine)}>
                  {run?.what === "pull" && <Spinner size={11} />}
                  {PULL}
                </Button>
              )}
              {push !== null && (
                <Button
                  size="small"
                  disabled={waits}
                  title={pushTitle(pushAs, project?.over_ssh === true)}
                  onClick={() => void pushProject(dir, machine)}
                >
                  {run?.what === "push" && <Spinner size={11} />}
                  {push}
                </Button>
              )}
              {offersMergeAll(work, busy) && (
                <Button kind="primary" size="small" disabled={waits || blocked} onClick={() => void mergeAll(dir, machine)}>
                  {MERGE_ALL}
                </Button>
              )}
            </div>
          )}
        </div>
        {run?.what === "merge-all" && (
          <p className="work-said work-merging" role="status">
            <Spinner size={12} />
            {MERGING}
          </p>
        )}
        {said !== undefined && <SaidBlock said={said} dir={dir} machine={machine} change={change} waits={waits} />}
        {parts.rows.length > 0 && (
          <ul className="work-rows" aria-label="Threads with work">
            {parts.rows.map((row) => (
              <ThreadRow key={row.work.thread} row={row} {...rowProps} />
            ))}
          </ul>
        )}
        {parts.merged.length > 0 && (
          <div className="work-merged">
            <button type="button" className="project-name archived-head" aria-expanded={mergedOpen} onClick={() => setMergedOpen(!mergedOpen)}>
              <span className="project-label">{mergedHead(parts.merged.length)}</span>
              <Icon name={mergedOpen ? "down" : "right"} size={13} className="project-chevron" />
            </button>
            {mergedOpen && (
              <ul className="work-rows work-rows-merged" aria-label="Merged threads">
                {parts.merged.map((row) => (
                  <ThreadRow key={row.work.thread} row={row} {...rowProps} />
                ))}
              </ul>
            )}
          </div>
        )}
        {change && <CheckRow dir={dir} machine={machine} />}
      </div>
    </section>
  );
}

/** What came of the section's last action: its sentences, a "Let the AI sort it out" or a Merge beside one, and the check. */
function SaidBlock({ said, dir, machine, change, waits }: { said: Said; dir: string; machine: string | null; change: boolean; waits: boolean }) {
  return (
    <div className="work-said" role="status">
      {said.lines.map((line, at) => (
        <p key={at} className={`work-said-line ${line.warn === true ? "work-warn" : ""}`}>
          <span>{line.text}</span>
          {change && line.sortOut !== undefined && (
            <Button kind="primary" size="small" disabled={waits} onClick={() => void sortOutInSection(dir, machine, line.sortOut!)}>
              {SORT_IT_OUT}
            </Button>
          )}
          {change && line.merge !== undefined && (
            <Button size="small" disabled={waits} onClick={() => void mergeInSection(dir, machine, line.merge!)}>
              Merge
            </Button>
          )}
        </p>
      ))}
      {said.check !== null && (
        <>
          <p className={`work-said-line ${said.check.ok ? "" : "work-warn"}`}>{checkWords(said.check)}</p>
          {!said.check.ok && (
            <details className="work-check">
              <summary>What it printed</summary>
              <pre className="mono">{said.check.said}</pre>
            </details>
          )}
        </>
      )}
    </div>
  );
}

interface RowProps {
  row: Row;
  dir: string;
  machine: string | null;
  branch: string;
  change: boolean;
  run: ProjectRun | undefined;
  /** The project folder has changes not committed: nothing can be merged now. */
  blocked: boolean;
  writing: string | null;
  setWriting: (thread: string | null) => void;
}

/** A thread of the project: its title (a click opens it), its branch, its state and its one action. */
function ThreadRow({ row, dir, machine, branch, change, run, blocked, writing, setWriting }: RowProps) {
  const id = row.work.thread;
  const title = useStore((state) => threadTitleOf(state, id, machine));
  const words = stateWords(row.state, branch);
  const actions = rowActions(row.state, change);
  const waits = run !== undefined;
  const open = () => openHit({ thread: id, machine });
  const press = (action: RowAction) => {
    switch (action) {
      case "merge":
        return void mergeInSection(dir, machine, id);
      case "commit-merge":
        return setWriting(writing === id ? null : id);
      case "sort-out":
        return void sortOutInSection(dir, machine, id);
      case "open":
        return open();
      case "undo":
        return void undoInSection(dir, machine, id);
      case "update":
        return void updateInSection(dir, machine, id);
    }
  };
  const merges = (action: RowAction) => action === "merge" || action === "commit-merge";
  return (
    <li className={`work-row ${row.state.kind === "merged" ? "work-row-merged" : ""}`}>
      <div className="work-row-line">
        <div className="work-row-text">
          <button type="button" className="work-row-title" title={title} onClick={open}>
            {title}
          </button>
          <span className="work-row-branch mono">{row.work.branch}</span>
        </div>
        <div className={`work-state ${words.warn ? "work-warn" : ""}`}>
          <span className="work-state-text">{words.text}</span>
          {words.detail !== null && <span className="work-state-detail">{words.detail}</span>}
        </div>
        {actions.length > 0 && (
          <div className="work-row-actions">
            {actions.map((action) => (
              <Button
                key={action}
                size="small"
                kind={action === "sort-out" ? "primary" : "plain"}
                disabled={waits || (merges(action) && blocked)}
                aria-expanded={action === "commit-merge" ? writing === id : undefined}
                onClick={() => press(action)}
              >
                {run?.thread === id && run.what === action && <Spinner size={11} />}
                {ACTION_LABEL[action]}
              </Button>
            ))}
          </div>
        )}
      </div>
      {writing === id && <CommitForm dir={dir} machine={machine} thread={id} title={title} running={run} onClose={() => setWriting(null)} />}
    </li>
  );
}

/** "Commit and merge": the commit's message, as the Changes pane asks for it, then the merge. */
function CommitForm({
  dir,
  machine,
  thread,
  title,
  running,
  onClose,
}: {
  dir: string;
  machine: string | null;
  thread: string;
  title: string;
  running: ProjectRun | undefined;
  onClose: () => void;
}) {
  const [text, setText] = useState(title);
  const box = useRef<HTMLTextAreaElement>(null);
  const form = useRef<HTMLFormElement>(null);
  const suggests = useStore((state) => suggestsFor(state, thread));
  const [suggesting, setSuggesting] = useState(false);
  const [noSuggestion, setNoSuggestion] = useState(false);
  const waits = running !== undefined;
  useEffect(() => box.current?.select(), []);
  const suggest = async () => {
    setSuggesting(true);
    setNoSuggestion(false);
    const written = suggestionText("commit", await propose(thread, "commit"));
    setSuggesting(false);
    if (written === null) return setNoSuggestion(true);
    setText(written);
    requestAnimationFrame(() => box.current?.focus());
  };
  return (
    <form
      ref={form}
      className="review-form work-form"
      onSubmit={(event) => {
        event.preventDefault();
        void commitAndMerge(dir, machine, thread, text).then((committed) => committed && onClose());
      }}
      onKeyDown={(event) => {
        if (isImeEvent(event) || event.key !== "Escape") return;
        // Escape closes this form, not the page.
        event.stopPropagation();
        if (!waits) onClose();
      }}
    >
      <div className="review-form-field">
        <label className="review-form-label">
          <span className="field-label">Commit message</span>
          <textarea
            ref={box}
            className="text-input review-message"
            rows={Math.min(6, Math.max(1, text.split("\n").length))}
            value={text}
            disabled={waits || suggesting}
            onChange={(event) => setText(event.target.value)}
            onKeyDown={(event) => {
              if (event.key !== "Enter" || event.shiftKey || isImeEvent(event)) return;
              event.preventDefault();
              form.current?.requestSubmit();
            }}
            spellCheck={false}
          />
        </label>
        {noSuggestion && (
          <p className="review-suggest-none" role="status">
            {NO_SUGGESTION}
          </p>
        )}
      </div>
      {suggests && <SuggestButton what="commit" suggesting={suggesting} disabled={waits} onClick={() => void suggest()} />}
      <div className="review-form-buttons">
        <Button kind="primary" size="small" type="submit" disabled={waits || text.trim() === ""}>
          {running?.what === "commit-merge" && <Spinner size={11} />}
          {ACTION_LABEL["commit-merge"]}
        </Button>
        <Button kind="quiet" size="small" disabled={waits} onClick={onClose}>
          Cancel
        </Button>
      </div>
    </form>
  );
}

/**
 * The command run after a Merge all, saved on Enter and when the field is
 * left (as the project's name); an empty one takes it away. Escape puts back
 * what was there.
 */
function CheckRow({ dir, machine }: { dir: string; machine: string | null }) {
  const kept = useStore((state) => projectCheckOf(state, dir, machine)) ?? "";
  const [typed, setTyped] = useState(kept);
  const keptNow = useRef(kept);
  keptNow.current = kept;
  const dropped = useRef(false);
  useEffect(() => setTyped(kept), [kept]);
  const save = () => {
    if (dropped.current) {
      dropped.current = false;
      setTyped(keptNow.current);
      return;
    }
    const next = typed.trim();
    if (next === keptNow.current.trim()) {
      setTyped(keptNow.current);
      return;
    }
    void setProjectCheck(dir, machine, next).then((saved) => {
      if (!saved) setTyped(keptNow.current);
    });
  };
  return (
    <div className="setting work-check-row">
      <div className="setting-text">
        <label className="setting-title" htmlFor="project-check">
          {CHECK_LABEL}
        </label>
      </div>
      <div className="setting-control">
        <input
          id="project-check"
          className="text-input mono work-check-input"
          type="text"
          value={typed}
          maxLength={CHECK_MAX}
          placeholder={CHECK_PLACEHOLDER}
          spellCheck={false}
          autoComplete="off"
          aria-label={CHECK_LABEL}
          onChange={(event) => setTyped(event.target.value)}
          onBlur={save}
          onKeyDown={(event) => {
            if (isImeEvent(event)) return;
            if (event.key === "Enter") event.currentTarget.blur();
            else if (event.key === "Escape") {
              // (Not the page's Escape: the field lets go of what was typed.)
              event.preventDefault();
              event.stopPropagation();
              dropped.current = true;
              event.currentTarget.blur();
            }
          }}
        />
      </div>
    </div>
  );
}

// ───────────────────────── a thread's Changes pane ─────────────────────────

/** Where a thread lives and whether its engine can say what it has to merge. */
function usePaneWork(thread: ThreadSnapshot) {
  const { meta } = thread;
  const machine = useStore((state) => state.home[meta.id] ?? null);
  const capable = useStore((state) => mergesProjects(state, machine));
  const capabilities = useCapabilities(machine);
  const ownCopy = Boolean(meta.workspace) && meta.no_project !== true;
  useEffect(() => {
    if (capable && ownCopy) void loadProjectWork(meta.project_dir, machine);
  }, [capable, ownCopy, meta.project_dir, machine, capabilities]);
  const work = useStore((state) => (capable && ownCopy ? projectWorkOf(state, meta.project_dir, machine) : undefined));
  const merging = useStore((state) => projectRunOf(state, meta.project_dir, machine)?.what === "merge-all");
  return { machine, work, merging, ownCopy: capable && ownCopy };
}

/**
 * The line above a thread's actions in its Changes pane, for a thread with
 * a copy of its own: behind (Update), clashing (Let the AI sort it out) or
 * being combined (Undo), and what came of those. The states without the
 * buttons for a device that may only look (`change` false). `reload`: what
 * the thread changed is looked at again after an Update or an Undo.
 */
export function PaneMergeLine({ thread, change, reload }: { thread: ThreadSnapshot; change: boolean; reload: () => void }) {
  const { meta } = thread;
  const { machine, work, merging, ownCopy } = usePaneWork(thread);
  const [said, setSaid] = useState<SaidLine | null>(null);
  const [running, setRunning] = useState<RowAction | null>(null);
  useEffect(() => {
    setSaid(null);
    setRunning(null);
  }, [meta.id]);
  const busy = meta.status === "running" || meta.status === "waiting_approval";
  const entry = work?.threads.find((one) => one.thread === meta.id);
  if (!ownCopy || work === undefined) return null;
  const branch = branchOf(work);
  const line = entry === undefined ? null : paneLine(threadState(entry, busy), branch);
  if (line === null && said === null && !merging) return null;

  const act = async (action: RowAction, todo: () => Promise<SaidLine | null>) => {
    if (running !== null) return;
    setRunning(action);
    setSaid(null);
    const answer = await todo();
    setRunning(null);
    setSaid(answer);
    if (action === "update" || action === "undo" || action === "merge") reload();
  };
  const press = (action: RowAction) => {
    if (action === "update") void act(action, () => updateThread(meta.id, machine));
    else if (action === "sort-out") void act(action, () => sortOutThread(meta.id, machine, branch));
    else if (action === "undo") void act(action, () => askUndoCombining(meta.id, machine));
  };

  return (
    <div className={`review-merge ${change ? "" : "review-merge-alone"}`}>
      {merging && (
        <p className="review-merge-line" role="status">
          <Spinner size={11} />
          <span>{MERGING}</span>
        </p>
      )}
      {line !== null && (
        <p className={`review-merge-line ${line.warn ? "work-warn" : ""}`}>
          <span>{line.text}</span>
          {change && (
            <Button
              size="small"
              kind={line.action === "sort-out" ? "primary" : "plain"}
              disabled={running !== null || busy || merging}
              onClick={() => press(line.action)}
            >
              {running === line.action && <Spinner size={11} />}
              {ACTION_LABEL[line.action]}
            </Button>
          )}
        </p>
      )}
      {said !== null && (
        <SaidHere
          said={said}
          change={change}
          waits={running !== null || busy || merging}
          onSortOut={() => void act("sort-out", () => sortOutThread(meta.id, machine, branch))}
          onMerge={() => void act("merge", () => mergeThreadNow(meta.id, machine))}
        />
      )}
    </div>
  );
}

/** One sentence of what came of an action in the Changes pane, with what goes beside it. */
function SaidHere({
  said,
  change,
  waits,
  onSortOut,
  onMerge,
}: {
  said: SaidLine;
  change: boolean;
  waits: boolean;
  onSortOut: () => void;
  onMerge: () => void;
}) {
  return (
    <p className={`review-merge-line ${said.warn === true ? "work-warn" : ""}`} role="status">
      <span>{said.text}</span>
      {change && said.sortOut !== undefined && (
        <Button kind="primary" size="small" disabled={waits} onClick={onSortOut}>
          {SORT_IT_OUT}
        </Button>
      )}
      {change && said.merge !== undefined && (
        <Button size="small" disabled={waits} onClick={onMerge}>
          Merge
        </Button>
      )}
    </p>
  );
}

/**
 * The Merge action's refusal for a clash, in the Changes pane: the engine's
 * sentence with "Let the AI sort it out" beside it (instead of a notice).
 * `null` when the refusal is another one (it is a notice, as before).
 */
export function MergeRefusal({ thread, text, onDone }: { thread: ThreadSnapshot; text: string; onDone: () => void }) {
  const { machine, work } = usePaneWork(thread);
  const [said, setSaid] = useState<SaidLine | null>(null);
  const [running, setRunning] = useState(false);
  // (Once a combining is open in its copy, the line above says so instead.)
  const combining = work?.threads.find((one) => one.thread === thread.meta.id)?.combining != null;
  if (!isClashRefusal(text) || (combining && said === null)) return null;
  const sortOut = async () => {
    setRunning(true);
    const answer = await sortOutThread(thread.meta.id, machine, branchOf(work));
    setRunning(false);
    if (answer === null) onDone();
    else setSaid(answer);
  };
  const merge = async () => {
    setRunning(true);
    setSaid(await mergeThreadNow(thread.meta.id, machine));
    setRunning(false);
  };
  if (said !== null) return <SaidHere said={said} change waits={running} onSortOut={() => void sortOut()} onMerge={() => void merge()} />;
  return (
    <p className="review-merge-line work-warn" role="alert">
      <span>{text}</span>
      <Button kind="primary" size="small" disabled={running} onClick={() => void sortOut()}>
        {running && <Spinner size={11} />}
        {SORT_IT_OUT}
      </Button>
    </p>
  );
}

/** Whether a merge refusal is said in the pane (a clash, with an engine that can bring the project's work in). */
export function refusalShownHere(text: string, thread: string): boolean {
  const state = getState();
  return isClashRefusal(text) && mergesProjects(state, state.home[thread] ?? null);
}
