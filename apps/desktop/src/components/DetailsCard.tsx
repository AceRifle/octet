// A thread's details card, at the top right of its page: the computer and
// folder, where it works, its branch and what can be done with its changes,
// its pull request, what it changed, the threads it started and the notes
// about how it runs here. lib/details.ts says which rows it has.

import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";

import {
  ABOUT_THIS_THREAD,
  detailRows,
  FINISHED_SUB_AGENTS,
  finishedSubAgentsCount,
  notesCount,
  splitSubAgents,
  subAgentsLine,
  toggleAbout,
  type ChangesKnown,
  type DetailRow,
  type SubAgent,
} from "../lib/details";
import { contextRow, type ContextRow } from "../lib/contextrow";
import { folderLabel, mergedExtraDirs, type ExtraDirEntry } from "../lib/extradirs";
import { agoShort } from "../lib/format";
import { isImeEvent } from "../lib/ime";
import { gitActions, type GitAction } from "../lib/gitactions";
import { readsCopy } from "../lib/machines";
import { atTheComputer } from "../lib/phone";
import { canMoveThread } from "../lib/projectrelocate";
import { branchTitle, prNumber, prStateWord, prTitle, prTone } from "../lib/pullrequests";
import {
  addProjectExtraDir,
  addThreadExtraDirs,
  canAlertControls,
  canExtraDirs,
  canPrExtras,
  canProjectRelocate,
  canPromoteWorktree,
  getState,
  openAutomations,
  openChangesAt,
  openFolder,
  openLink,
  openMoveThread,
  pickExtraFolder,
  promoteWorktree,
  removeProjectExtraDir,
  removeThreadExtraDir,
  selectThread,
  setThreadMuted,
  showHelpersPane,
  toast,
  useStore,
} from "../lib/store";
import type { AiTask } from "../lib/tasks";
import { threadNotes } from "../lib/transcript";
import type { DiffView, ThreadSnapshot } from "../lib/types";
import { PullRequestExtras } from "./PullRequest";
import { Choice, Icon, IconButton, Popover, Spinner, type IconName } from "./ui";

/** How the card is shown: beside the conversation, or over it (a narrow window, a phone). */
export type CardMode = "beside" | "over";

export function DetailsCard({
  thread,
  open,
  mode,
  changes,
  diff,
  problem,
  onOpenChanges,
  onOpenHelpers,
  onClose,
}: {
  thread: ThreadSnapshot;
  open: boolean;
  mode: CardMode;
  /** What the thread changed, as far as the page knows. */
  changes: ChangesKnown;
  /** What the Changes pane last heard (for when its actions can be done). */
  diff: DiffView | null;
  /** Why the changes could not be said, in the engine's words. */
  problem: string | null;
  onOpenChanges: () => void;
  onOpenHelpers?: () => void;
  onClose: () => void;
}) {
  const { meta } = thread;
  // Subscribe only to the slices `detailRows` reads so streaming deltas do not redraw the card.
  const threads = useStore((state) => state.threads);
  const home = useStore((state) => state.home);
  const machines = useStore((state) => state.machines);
  const connect = useStore((state) => state.connect);
  const info = useStore((state) => state.info);
  const automations = useStore((state) => state.automations);
  const threadGit = useStore((state) => state.threadGit);
  const unread = useStore((state) => state.unread);
  const settings = useStore((state) => state.settings);
  const capabilities = useStore((state) => state.capabilities);
  const notes = useStore((state) => threadNotes(state.transcripts[meta.id]));
  const transcriptItems = useStore((state) => state.transcripts[meta.id]?.items);
  const rows = useMemo(
    () => detailRows(getState(), meta.id, changes),
    [meta.id, changes, threads, home, machines, connect, info, automations, threadGit, unread, notes, transcriptItems],
  );
  const machineId = home[meta.id] ?? null;
  const remoteMachine = machineId !== null ? machines[machineId] : undefined;
  const isReadOnlyCopy = remoteMachine !== undefined && readsCopy(remoteMachine);
  const showExtraDirs =
    canExtraDirs(getState(), meta.id) &&
    meta.no_project !== true &&
    !meta.read_only &&
    meta.parent === null &&
    !isReadOnlyCopy;
  const mayActOnExtraDirs = !meta.archived && !isReadOnlyCopy;
  const showMoveProject =
    !isReadOnlyCopy &&
    connect?.rights !== "look" &&
    canMoveThread(thread, canProjectRelocate(getState(), meta.id));
  const showMuteAlerts =
    !isReadOnlyCopy &&
    connect?.rights !== "look" &&
    !meta.archived &&
    meta.parent === null &&
    canAlertControls(getState(), meta.id);
  const extraDirEntries = useMemo(
    () =>
      showExtraDirs
        ? mergedExtraDirs(
            meta.project_dir,
            machineId === null ? settings?.project_extra_dirs : undefined,
            meta.extra_dirs,
          )
        : [],
    [showExtraDirs, meta.project_dir, meta.extra_dirs, machineId, settings?.project_extra_dirs, capabilities],
  );
  /** How full the AI's memory is: the card's last row, as T3 Code's thread details show it. */
  const context = contextRow(thread.usage);
  const card = useRef<HTMLElement>(null);
  const busy = meta.status === "running" || meta.status === "waiting_approval";
  const [promoting, setPromoting] = useState(false);
  const showPromoteWorktree =
    !isReadOnlyCopy &&
    connect?.rights !== "look" &&
    !busy &&
    !meta.archived &&
    meta.no_project !== true &&
    meta.parent === null &&
    (meta.side_of ?? null) === null &&
    meta.workspace === null &&
    canPromoteWorktree(getState(), meta.id);

  const onPromoteWorktree = async () => {
    if (promoting) return;
    setPromoting(true);
    try {
      await promoteWorktree(meta.id);
    } finally {
      setPromoting(false);
    }
  };

  // Over the conversation: a click elsewhere or Escape closes it (the Details button toggles it itself).
  useEffect(() => {
    if (!open || mode !== "over") return;
    const onDown = (event: MouseEvent) => {
      const target = event.target as Element | null;
      if (card.current?.contains(target as Node)) return;
      if (target?.closest?.("#details-button, .popover")) return;
      onClose();
    };
    const onKey = (event: KeyboardEvent) => {
      if (isImeEvent(event) || event.key !== "Escape" || document.querySelector(".popover, .dialog-backdrop") !== null) return;
      event.stopPropagation();
      onClose();
      document.getElementById("details-button")?.focus();
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey, true);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey, true);
    };
  }, [open, mode, onClose]);

  const pick = (action: GitAction) => {
    if (mode === "over") onClose();
    openChangesAt(meta.id, action);
  };

  return (
    <aside
      ref={card}
      className={`details details-${mode}`}
      aria-label="Details of this thread"
      hidden={!open}
    >
      {rows.map((row, index) => (
        <Row
          key={`${row.kind}-${index}`}
          row={row}
          thread={thread}
          busy={busy}
          diff={diff}
          problem={problem}
          showPromoteWorktree={showPromoteWorktree}
          promoting={promoting}
          onPromoteWorktree={() => void onPromoteWorktree()}
          onPick={pick}
          onOpenChanges={() => {
            if (mode === "over") onClose();
            onOpenChanges();
          }}
          onOpenHelpers={() => {
            if (mode === "over") onClose();
            if (onOpenHelpers !== undefined) onOpenHelpers();
            else showHelpersPane(true);
          }}
        />
      ))}
      {showMuteAlerts && (
        <>
          {rows.length > 0 && <hr className="details-line" />}
          <div className="details-group details-move-project">
            <button
              type="button"
              className="button button-quiet details-extra-add"
              onClick={() => void setThreadMuted(meta.id, meta.muted !== true)}
            >
              <Icon name={meta.muted === true ? "bell" : "bellOff"} size={12} />{" "}
              {meta.muted === true ? "Unmute alerts" : "Mute alerts"}
            </button>
          </div>
        </>
      )}
      {showMoveProject && (
        <>
          {(rows.length > 0 || showMuteAlerts) && <hr className="details-line" />}
          <div className="details-group details-move-project">
            <button
              type="button"
              className="button button-quiet details-extra-add"
              onClick={() => {
                if (mode === "over") onClose();
                openMoveThread(meta.id);
              }}
            >
              <Icon name="folder" size={12} /> Move to project…
            </button>
          </div>
        </>
      )}
      {showExtraDirs && (
        <>
          {(rows.length > 0 || showMoveProject) && <hr className="details-line" />}
          <ExtraDirsSection
            threadId={meta.id}
            projectDir={meta.project_dir}
            machineId={machineId}
            entries={extraDirEntries}
            mayAct={mayActOnExtraDirs}
          />
        </>
      )}
      {context !== null && (
        <>
          {(rows.length > 0 || showMoveProject || showExtraDirs) && <hr className="details-line" />}
          <ContextLine row={context} />
        </>
      )}
    </aside>
  );
}

/** Extra read-context folders linked to this project or thread. */
function ExtraDirsSection({
  threadId,
  projectDir,
  machineId,
  entries,
  mayAct,
}: {
  threadId: string;
  projectDir: string;
  machineId: string | null;
  entries: readonly ExtraDirEntry[];
  mayAct: boolean;
}) {
  const canPickLocally = mayAct && machineId === null && atTheComputer();

  const onAdd = async (scope: "thread" | "project") => {
    const picked = await pickExtraFolder();
    if (!picked) return;
    if (scope === "thread") {
      const added = await addThreadExtraDirs(threadId, [picked]);
      if (added.length > 0) {
        toast("info", `Added folder ${folderLabel(picked)} as extra context.`);
      }
    } else {
      const added = await addProjectExtraDir(projectDir, picked, machineId);
      if (added) {
        toast("info", `Added folder ${folderLabel(picked)} to project context.`);
      }
    }
  };

  return (
    <div className="details-group details-extra-dirs">
      <p className="details-heading">Extra context folders</p>
      {entries.length > 0 ? (
        <ul className="details-extra-list" aria-label="Extra context folders">
          {entries.map((entry) => (
            <li key={`${entry.scope}-${entry.path}`} className="details-extra-item" title={entry.path}>
              <Icon name="folder" size={14} className="details-icon" />
              <span className="details-extra-name">{entry.label}</span>
              {entry.scope === "project" && <span className="details-extra-badge">Project</span>}
              {mayAct && (
                <IconButton
                  icon="x"
                  size={12}
                  label={`Remove ${entry.label}`}
                  onClick={() => {
                    if (entry.scope === "project") {
                      void removeProjectExtraDir(projectDir, entry.path, machineId);
                    } else {
                      void removeThreadExtraDir(threadId, entry.path);
                    }
                  }}
                />
              )}
            </li>
          ))}
        </ul>
      ) : (
        <p className="details-extra-empty">No extra folders linked.</p>
      )}
      {canPickLocally && (
        <div className="details-extra-actions">
          <button
            type="button"
            className="button button-quiet details-extra-add"
            onClick={() => void onAdd("thread")}
          >
            Add to thread
          </button>
          <button
            type="button"
            className="button button-quiet details-extra-add"
            onClick={() => void onAdd("project")}
          >
            Add to project
          </button>
        </div>
      )}
    </div>
  );
}

/** T3 Code's usage row for the context window: the label, a thin bar, "used / max". */
function ContextLine({ row }: { row: ContextRow }) {
  return (
    <div className="details-usage" tabIndex={0} title={row.lines.join("\n")} aria-label={`${row.label}: ${row.aria}`}>
      <span className="details-usage-label">{row.label}</span>
      {row.fill !== null ? (
        <span className="details-usage-bar" aria-hidden="true">
          {row.fill > 0 && (
            <span
              className={`details-usage-fill ${row.tone !== null ? `details-usage-${row.tone}` : ""}`}
              style={{ width: `max(${row.fill}%, 6px)` }}
            />
          )}
        </span>
      ) : (
        <span />
      )}
      <span className="details-usage-value">{row.value}</span>
    </div>
  );
}

function Line({ icon, children, end, title }: { icon: IconName; children: ReactNode; end?: ReactNode; title?: string }) {
  return (
    <div className="details-row" title={title}>
      <Icon name={icon} size={16} className="details-icon" />
      <span className="details-words">{children}</span>
      {end}
    </div>
  );
}

/** A row that does something when clicked: the whole row is the button. */
function RowButton({
  icon,
  children,
  end,
  title,
  label,
  onClick,
}: {
  icon: IconName;
  children: ReactNode;
  end?: ReactNode;
  title?: string;
  label?: string;
  onClick: () => void;
}) {
  return (
    <button type="button" className="details-row details-button" title={title} aria-label={label} onClick={onClick}>
      <Icon name={icon} size={16} className="details-icon" />
      <span className="details-words">{children}</span>
      {end}
    </button>
  );
}

function SubAgentItem({ child }: { child: SubAgent }) {
  return (
    <li>
      <button
        type="button"
        className="details-row details-button details-agent"
        title={`Open ${child.title}`}
        onClick={() => selectThread(child.id)}
      >
        <span className={`details-agent-mark card-state-${child.state?.mark ?? "idle"}`} aria-hidden="true">
          {child.state?.mark === "running" ? <Spinner size={10} /> : <Icon name="agent" size={14} />}
        </span>
        <span className="details-words">{child.title}</span>
        <span className="details-end">
          {child.state !== null ? `${child.state.words} · ` : ""}
          {agoShort(child.updated)}
        </span>
      </button>
    </li>
  );
}

/** Active sub-agents shown directly; finished ones grouped under a folded toggle. */
export function SubAgents({
  thread,
  working,
  threads,
  onOpenOverview,
}: {
  thread: string;
  working: number;
  threads: readonly SubAgent[];
  onOpenOverview?: () => void;
}) {
  const [finishedOpen, setFinishedOpen] = useState(false);
  const { active, finished } = splitSubAgents(threads);
  const finishedListId = `finished-sub-agents-${thread}`;
  return (
    <div className="details-group details-sub-agents">
      <div className="details-sub-head">
        <p className="details-heading">{subAgentsLine(working)}</p>
        <button
          type="button"
          className="button button-quiet button-small details-sub-overview"
          title="Open helpers & swarm overview"
          onClick={() => (onOpenOverview !== undefined ? onOpenOverview() : showHelpersPane(true))}
        >
          Overview
        </button>
      </div>
      {active.length > 0 && (
        <ul className="details-list">
          {active.map((child) => (
            <SubAgentItem key={child.id} child={child} />
          ))}
        </ul>
      )}
      {finished.length > 0 && (
        <>
          <button
            type="button"
            className="details-row details-button details-sub-toggle"
            aria-expanded={finishedOpen}
            aria-controls={finishedOpen ? finishedListId : undefined}
            title={finishedOpen ? "Hide finished sub-agents" : "Show finished sub-agents"}
            onClick={() => setFinishedOpen((open) => !open)}
          >
            <Icon name="agent" size={14} className="details-icon" />
            <span className="details-words">{FINISHED_SUB_AGENTS}</span>
            <span className="details-end">
              <span aria-label={finishedSubAgentsCount(finished.length)}>{finished.length}</span>
              <Icon name="down" size={14} className={`details-chevron ${finishedOpen ? "details-chevron-open" : ""}`} />
            </span>
          </button>
          {finishedOpen && (
            <ul id={finishedListId} className="details-list details-list-finished">
              {finished.map((child) => (
                <SubAgentItem key={child.id} child={child} />
              ))}
            </ul>
          )}
        </>
      )}
    </div>
  );
}

/** The AI's own task list (Claude's TodoWrite, Codex's update_plan, etc.). */
function TasksRow({ items, done }: { items: readonly AiTask[]; done: number }) {
  return (
    <div className="details-group details-tasks">
      <div className="details-tasks-head">
        <span className="details-heading">Tasks</span>
        <span className="tag details-tasks-badge">
          {done} of {items.length}
        </span>
      </div>
      <ul className="details-tasks-list" aria-label="AI task list">
        {items.map((task, index) => (
          <li key={`${index}-${task.label}`} className={`details-task details-task-${task.status}`}>
            <span className="details-task-mark" aria-hidden="true">
              {task.status === "completed" ? (
                <Icon name="check" size={12} />
              ) : task.status === "in_progress" ? (
                <Spinner size={10} />
              ) : (
                <span className="details-task-dot" />
              )}
            </span>
            <span className="details-task-label">{task.label}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}

/** "About this thread": one row like the others, folded; a click unfolds the notes under it. */
function About({ thread, notes }: { thread: string; notes: readonly string[] }) {
  const [unfolded, setUnfolded] = useState(false);
  const list = `about-notes-${thread}`;
  return (
    <div className="details-group details-about">
      <button
        type="button"
        className="details-row details-button"
        aria-expanded={unfolded}
        aria-controls={unfolded ? list : undefined}
        title={unfolded ? "Fold the notes away" : "Show how this thread runs here"}
        onClick={() => setUnfolded(toggleAbout(thread, notes.length, unfolded))}
      >
        <Icon name="info" size={16} className="details-icon" />
        <span className="details-words">{ABOUT_THIS_THREAD}</span>
        <span className="details-end">
          <span aria-label={notesCount(notes.length)}>{notes.length}</span>
          <Icon name="down" size={14} className={`details-chevron ${unfolded ? "details-chevron-open" : ""}`} />
        </span>
      </button>
      {unfolded && (
        <ul id={list} className="about-notes details-notes">
          {notes.map((note) => (
            <li key={note}>{note}</li>
          ))}
        </ul>
      )}
    </div>
  );
}

function Row({
  row,
  thread,
  busy,
  diff,
  problem,
  showPromoteWorktree,
  promoting,
  onPromoteWorktree,
  onPick,
  onOpenChanges,
  onOpenHelpers,
}: {
  row: DetailRow;
  thread: ThreadSnapshot;
  busy: boolean;
  diff: DiffView | null;
  problem: string | null;
  showPromoteWorktree: boolean;
  promoting: boolean;
  onPromoteWorktree: () => void;
  onPick: (action: GitAction) => void;
  onOpenChanges: () => void;
  onOpenHelpers: () => void;
}) {
  const { meta } = thread;
  switch (row.kind) {
    case "computer":
      return (
        <Line
          icon="computer"
          end={
            row.folder !== null ? (
              <IconButton
                icon="folder"
                size={16}
                label={row.folderTitle}
                className="details-end-button"
                onClick={() => void openFolder(row.folder!)}
              />
            ) : undefined
          }
        >
          <span title={row.title} aria-label={row.label}>
            {row.name}
          </span>
        </Line>
      );
    case "works_in":
      return (
        <Line
          icon={row.words === "Its own copy" ? "copy" : "folder"}
          title={row.title}
          end={
            showPromoteWorktree ? (
              <button
                type="button"
                className="button button-quiet button-small"
                disabled={promoting}
                onClick={onPromoteWorktree}
              >
                {promoting ? "Moving…" : "Move to its own copy"}
              </button>
            ) : undefined
          }
        >
          {row.words}
        </Line>
      );
    case "origin":
      return (
        <RowButton icon="clock" title="Open the automations" onClick={openAutomations}>
          {row.words}
        </RowButton>
      );
    case "line":
      return <hr className="details-line" />;
    case "branch": {
      const title = branchTitle(row.branch, row.folder, row.folder !== null);
      const words = <span className="mono details-branch">{row.branch}</span>;
      return row.folder !== null ? (
        <RowButton icon="branch" title={title} onClick={() => void openFolder(row.folder!)}>
          {words}
        </RowButton>
      ) : (
        <Line icon="branch" title={title}>
          {words}
        </Line>
      );
    }
    case "git": {
      const choices = gitActions({ busy, running: false, diff, problem, ownCopy: Boolean(meta.workspace) });
      const commit = choices[0]!;
      return (
        <div className="details-row details-split">
          <button type="button" className="details-split-main" title={commit.title} onClick={() => onPick("commit")}>
            <Icon name="commit" size={16} className="details-icon" />
            <span className="details-words">Commit…</span>
          </button>
          <Popover
            width={280}
            align="end"
            button={({ open, toggle }) => (
              <IconButton
                icon="down"
                size={14}
                label="Commit, push, pull request or merge"
                className={`details-end-button ${open ? "details-end-open" : ""}`}
                aria-expanded={open}
                onClick={toggle}
              />
            )}
          >
            {(close) => (
              <div className="panel panel-menu">
                {choices.map((choice) => (
                  <Choice
                    key={choice.action}
                    title={choice.menuLabel}
                    detail={choice.enabled ? undefined : choice.title}
                    disabled={!choice.enabled}
                    onClick={() => {
                      close();
                      onPick(choice.action);
                    }}
                  />
                ))}
              </div>
            )}
          </Popover>
        </div>
      );
    }
    case "pull_request": {
      const tone = prTone(row.pr);
      const word = prStateWord(row.pr);
      const state = getState();
      const showExtras = canPrExtras(state, meta.id);
      const machineId = state.home[meta.id] ?? null;
      const remoteMachine = machineId !== null ? state.machines[machineId] : undefined;
      const readOnly = remoteMachine !== undefined && readsCopy(remoteMachine);
      const mayAct = !readOnly && state.connect?.rights !== "look";
      const canInsert = !readOnly && !meta.archived && !meta.read_only && state.connect?.rights !== "look";
      return (
        <>
          <RowButton
            icon={tone === "merged" ? "merged" : tone === "closed" ? "pull-request-closed" : tone === "draft" ? "pull-request-draft" : "pull-request"}
            title={prTitle(row.pr)}
            label={`${prTitle(row.pr)}. Opens it in the browser.`}
            onClick={() => void openLink(row.pr.url)}
            end={word !== null ? <span className={`details-end pr-${tone}`}>{word}</span> : undefined}
          >
            Pull request {prNumber(row.pr)}
          </RowButton>
          {showExtras && (
            <PullRequestExtras threadId={meta.id} pr={row.pr} mayAct={mayAct} canInsert={canInsert} />
          )}
        </>
      );
    }
    case "changes":
      return (
        <RowButton
          icon="file"
          title="Show what this thread changed"
          onClick={onOpenChanges}
          end={
            <span className="details-end">
              {row.files !== null && <span>{row.files === 0 ? "None" : `${row.files} ${row.files === 1 ? "file" : "files"}`}</span>}
              {(row.added > 0 || row.removed > 0) && (
                <span className="file-counts">
                  <span className="count-added">+{row.added}</span>
                  <span className="count-removed">−{row.removed}</span>
                </span>
              )}
            </span>
          }
        >
          Changes
        </RowButton>
      );
    case "tasks":
      return <TasksRow items={row.items} done={row.done} />;
    case "sub_agents":
      return (
        <SubAgents
          key={meta.id}
          thread={meta.id}
          working={row.working}
          threads={row.threads}
          onOpenOverview={onOpenHelpers}
        />
      );
    case "about":
      // (Its own state per thread: folded again each time a thread is opened.)
      return <About key={meta.id} thread={meta.id} notes={row.notes} />;
  }
}
