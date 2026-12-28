// The main area: one thread, or the start of a new one.

import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";

import { threadNeedsSignIn } from "../lib/carryon";
import { CLEAR_BUTTON, CLEAR_TEXT, CLEAR_TITLE } from "../lib/commands";
import {
  detailsOpen,
  docks,
  keepDetails,
  notesSeen,
  notesUnseen,
  NOTHING_KNOWN,
  projectWords,
  type ChangesKnown,
} from "../lib/details";
import { reviewFiles } from "../lib/diff";
import { pathShown } from "../lib/format";
import { isImeEvent } from "../lib/ime";
import { NO_PROJECT, NO_PROJECT_DETAIL } from "../lib/noproject";
import { FOLDER_NOT_FOUND } from "../lib/projectpages";
import { findEntry } from "../lib/menu";
import { showMenu } from "../lib/showmenu";
import { runThreadAction, threadEntriesOf } from "../lib/threadactions";
import type { ThreadAction } from "../lib/threadmenu";
import {
  awayConversation,
  awayKind,
  copyLine,
  lookOnly,
  offeredFor,
  readsCopy,
  runChoices,
  type MachineState,
  type Offered,
} from "../lib/machines";
import {
  accountsOf,
  askToClear,
  can,
  canIn,
  cancelWait,
  changesProjects,
  CLEAR,
  clearConversation,
  getState,
  loadMemory,
  machineOf,
  openFolder,
  pageAskDone,
  projectGone,
  projectNameOf,
  renameThread,
  saveMemory,
  selectThread,
  signIn,
  browserOf,
  canBrowse,
  canComputerUse,
  canSideQuestion,
  computerOf,
  connectionOf,
  loadBrowser,
  loadComputerState,
  setReviewing,
  showBrowser,
  showComputer,
  showHelpersPane,
  showSideQuestion,
  showTerminals,
  showsProjects,
  unarchiveThread,
  useStore,
} from "../lib/store";
import { useKeyHints, useNarrow } from "../lib/narrow";
import { atTheComputer } from "../lib/phone";
import { ANSWER_ELSEWHERE } from "../lib/questions";
import { helperRollup } from "../lib/threadlist";
import { threadNotes } from "../lib/transcript";
import type { ThreadSnapshot } from "../lib/types";
import { dragRegion, useWindowFrame } from "../lib/windowframe";
import { browserButton } from "../lib/browser";
import { matchesShortcut } from "../lib/shortcuts";
import { BackButton } from "./Back";
import { MissingMark, ProjectBadge, ShowListButton } from "./Sidebar";
import { BrowserPane, browserHint } from "./BrowserPane";
import { Composer } from "./Composer";
import { ComputerPane } from "./ComputerPane";
import { ContinueDialog, useDestinations } from "./ContinueDialog";
import { QuestionPanel } from "./QuestionPanel";
import { DetailsCard } from "./DetailsCard";
import { HelpersPane } from "./HelpersPane";
import { ReviewPane, useReview } from "./ReviewPane";
import { SideQuestionPane } from "./SideQuestionPane";
import { focusTerminalSoon, TerminalPane } from "./TerminalPane";
import { Transcript } from "./Transcript";
import { WaitCard } from "./WaitCard";
import { Button, Dialog, Icon, IconButton, Logo, Spinner, type IconName } from "./ui";

/** The notes every AI working in a project is given, to read and change. */
function MemoryDialog({
  project,
  machine,
  onClose,
}: {
  project: string;
  /** The computer the project is on; `null`: this one. */
  machine: string | null;
  onClose: () => void;
}) {
  /** `null` until the notes have arrived. */
  const [text, setText] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    let current = true;
    loadMemory(project, machine).then(
      (notes) => current && setText(notes),
      (err: unknown) => current && setProblem(err instanceof Error ? err.message : String(err)),
    );
    return () => {
      current = false;
    };
  }, [project, machine]);

  const save = async () => {
    if (text === null || saving) return;
    setSaving(true);
    const saved = await saveMemory(project, text, machine);
    setSaving(false);
    if (saved) onClose();
  };

  return (
    <Dialog
      wide
      title="What Octet remembers for this project"
      onClose={onClose}
      actions={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button kind="primary" disabled={text === null || saving} onClick={() => void save()}>
            Save
          </Button>
        </>
      }
    >
      <p>Given to every AI in this project when a conversation starts.</p>
      {problem !== null ? (
        <p className="dialog-problem" role="alert">
          {problem}
        </p>
      ) : text === null ? (
        <p className="starting">
          <Spinner /> Loading…
        </p>
      ) : (
        <textarea
          className="text-area"
          rows={12}
          value={text}
          autoFocus
          spellCheck={false}
          placeholder="Nothing yet. Write one note per line, for example: - We use pnpm, not npm."
          aria-label="What Octet remembers for this project"
          onChange={(event) => setText(event.target.value)}
        />
      )}
    </Dialog>
  );
}

/** Asks before a new conversation starts in the thread: the AI is not told what was said above. */
export function ClearDialog({ thread }: { thread: string }) {
  const [asking, setAsking] = useState(false);
  const cancel = () => askToClear(null);
  return (
    <Dialog
      title={CLEAR_TITLE}
      onClose={cancel}
      actions={
        <>
          <Button onClick={cancel}>Cancel</Button>
          <Button
            kind="primary"
            disabled={asking}
            onClick={() => {
              setAsking(true);
              void clearConversation(thread).finally(() => setAsking(false));
            }}
          >
            {CLEAR_BUTTON}
          </Button>
        </>
      }
    >
      <p>{CLEAR_TEXT}</p>
    </Dialog>
  );
}

/**
 * A toggle of the header, icon only (T3 Code's panel layout controls): its
 * words in the tooltip, pressed while its pane is open, a count as a small
 * number on the icon and something not looked at yet as a dot.
 */
function HeadButton({
  id,
  icon,
  pressed,
  count,
  countLabel,
  dot,
  title,
  onClick,
}: {
  id: string;
  icon: IconName;
  pressed: boolean;
  count?: number | null;
  /** What a screen reader says of the count ("2 open"). */
  countLabel?: string;
  /** A small dot: something in there has not been looked at. */
  dot?: boolean;
  /** The tooltip, and what a screen reader says of the button. */
  title: string;
  onClick: () => void;
}) {
  const counted = count !== null && count !== undefined && count > 0;
  return (
    <button
      type="button"
      id={id}
      className={`head-button ${pressed ? "head-button-on" : ""}`}
      aria-pressed={pressed}
      title={title}
      aria-label={counted && countLabel !== undefined ? `${title}, ${countLabel}` : title}
      onClick={onClick}
    >
      <Icon name={icon} size={16} />
      {counted && (
        <span className={`head-count ${dot === true ? "head-count-alert" : ""}`} aria-hidden="true">
          {count > 99 ? "99+" : count}
        </span>
      )}
      {dot === true && !counted && <span className="head-dot" aria-hidden="true" />}
    </button>
  );
}

/**
 * The project in the header's breadcrumb: its mark and name; a click opens
 * the folder where that works. A right-click (or the Menu key) gives the
 * project's menu, as its heading in the list does (see ContextMenu).
 */
function ProjectCrumb({
  meta,
  opens,
  home,
  local,
  machine,
  starts,
}: {
  meta: ThreadSnapshot["meta"];
  opens: boolean;
  home: string | null;
  local: boolean;
  /** The computer the project is on; `null`: this one. */
  machine: string | null;
  /** A thread can be started there from here. */
  starts: boolean;
}) {
  const none = meta.no_project === true;
  /** Its project's name there (the person's name for it, else its folder's), and whether its folder is gone. */
  const named = useStore((state) => projectNameOf(state, meta.project_dir, machine));
  const gone = useStore((state) => !none && projectGone(state, meta.project_dir, machine));
  // (The Projects page is at the computer, in a wide window.)
  const narrow = useNarrow();
  const pages = useStore((state) => !none && showsProjects(state, machine)) && atTheComputer() && !narrow;
  const change = useStore((state) => changesProjects(state, machine));
  const menu = {
    "data-project": none ? "" : meta.project_dir,
    "data-project-machine": machine ?? "",
    "data-project-starts": starts && !gone ? "yes" : "no",
    "data-no-project": none ? "yes" : undefined,
    "data-project-pages": pages ? "yes" : undefined,
    "data-project-change": pages && change ? "yes" : undefined,
    "data-project-missing": gone ? "yes" : undefined,
  };
  const name = projectWords(meta, () => named);
  const inside = (
    <>
      <ProjectBadge name={named} none={none} />
      <span className="crumb-name">{name}</span>
      {gone && <MissingMark size={12} />}
    </>
  );
  const path = none ? NO_PROJECT_DETAIL : pathShown(meta.project_dir, home, local);
  const where = gone ? `${FOLDER_NOT_FOUND}: ${path}` : path;
  if (!opens || gone) {
    return (
      <span className="crumb crumb-project" title={where} {...menu}>
        {inside}
      </span>
    );
  }
  return (
    <button
      type="button"
      className="crumb crumb-project crumb-button"
      title={none ? `${NO_PROJECT_DETAIL} Opens its folder.` : `${where} · Opens the folder`}
      aria-label={none ? `${NO_PROJECT}. Open this thread's folder` : `${name}. Open the folder`}
      {...menu}
      onClick={() => void openFolder(meta.project_dir)}
    >
      {inside}
    </button>
  );
}

function Header({
  thread,
  changes,
  reviewing,
  onReview,
  terminals,
  terminalShown,
  canTerminal,
  onTerminal,
  browserShown,
  browserTabs,
  hasBrowser,
  onBrowser,
  computerShown,
  hasComputer,
  computerActive,
  onComputer,
  sideQuestionShown,
  hasSideQuestion,
  onSideQuestion,
  helpersShown,
  hasHelpers,
  activeHelpers,
  helpersNeedsYou,
  onHelpers,
  machine,
  offered,
  onContinue,
  detailsShown,
  notesDot,
  onDetails,
}: {
  thread: ThreadSnapshot;
  /** The details card is open. */
  detailsShown: boolean;
  /** The thread has notes not yet unfolded under "About this thread" in the card. */
  notesDot: boolean;
  onDetails: () => void;
  browserShown: boolean;
  /** How many tabs the thread's browser has open. */
  browserTabs: number;
  /** The thread's engine has a browser (or the thread already has tabs); else there is no button for one. */
  hasBrowser: boolean;
  onBrowser: () => void;
  computerShown: boolean;
  hasComputer: boolean;
  computerActive: boolean;
  onComputer: () => void;
  sideQuestionShown: boolean;
  hasSideQuestion: boolean;
  onSideQuestion: () => void;
  helpersShown: boolean;
  hasHelpers: boolean;
  activeHelpers: number;
  helpersNeedsYou: number;
  onHelpers: () => void;
  /** Continue the conversation on another computer; `null` when it cannot go anywhere from here. */
  onContinue: (() => void) | null;
  /** The other computer the thread is on; `undefined` for a thread of this one. */
  machine: MachineState | undefined;
  /** What can be done with it from here. */
  offered: Offered;
  /** How many files the thread changed, once known. */
  changes: number | null;
  reviewing: boolean;
  onReview: () => void;
  /** How many terminals the thread has open. */
  terminals: number;
  terminalShown: boolean;
  /** The engine that is running has terminals; else there is no button for one. */
  canTerminal: boolean;
  onTerminal: () => void;
}) {
  const { meta } = thread;
  const home = useStore((state) => state.info?.home ?? null);
  const parent = useStore((state) => (meta.parent !== null ? state.threads[meta.parent] : undefined));
  const [renaming, setRenaming] = useState(false);
  const [remembering, setRemembering] = useState(false);
  /** What the list's menu asked of this page (opening the thread first). */
  const pageAsk = useStore((state) => (state.pageAsk?.thread === meta.id ? state.pageAsk.ask : null));
  /** Connect's copy of its computer is read: only reading works. */
  const copyRead = readsCopy(machine);
  /** Its folder is one this computer can open (never so on a phone). */
  const opens = offered.here && atTheComputer();
  const input = useRef<HTMLInputElement>(null);
  const narrow = useNarrow();
  const hints = useKeyHints();
  const ownFrame = useWindowFrame().own;
  /** The thread's engine can start a new conversation in it (capability `clear`). */
  const clears = useStore((state) => canIn(state, meta.id, CLEAR));
  /** The question "Start a new conversation here?" is on screen (from this menu, `/clear` or the palette). */
  const clearing = useStore((state) => state.clearing === meta.id);
  /** A thread can be started in its project from here (on another computer only while that can be done). */
  const starts = useStore(
    (state) => machine === undefined || runChoices(state.connect, state.machines).some((one) => one.id === machine.id),
  );
  /** The thread's menu is open (from a click on the title). */
  const [menuShown, setMenuShown] = useState(false);
  const title = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    setRenaming(false);
    setRemembering(false);
  }, [meta.id]);
  useEffect(() => {
    if (renaming) input.current?.select();
  }, [renaming]);

  /** An entry of the thread menu, chosen here: what needs this page is done by it. */
  const pick = (action: ThreadAction) => {
    if (action === "rename") setRenaming(true);
    else if (action === "remember") setRemembering(true);
    else if (action === "continue") onContinue?.();
    else runThreadAction(getState(), meta.id, action);
  };
  // Asked from the list's menu: done once the page is there (and only what can be done from here).
  useEffect(() => {
    if (pageAsk === null) return;
    pageAskDone();
    const entry = findEntry(threadEntriesOf(getState(), meta.id), pageAsk);
    if (entry !== null && entry.disabled !== true) pick(pageAsk);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pageAsk, meta.id]);

  /** The thread's menu, under its title (T3 Code's header): the same as a right-click on its card. */
  const showThreadMenu = (byKey: boolean) => {
    const rect = title.current?.getBoundingClientRect();
    setMenuShown(true);
    void showMenu({
      entries: threadEntriesOf(getState(), meta.id),
      at: { x: rect?.left ?? 0, y: (rect?.bottom ?? 0) + 4 },
      atPointer: false,
      byKey,
      onChoose: (id) => pick(id as ThreadAction),
      onClose: () => setMenuShown(false),
    });
  };

  const finish = (save: boolean) => {
    if (save && input.current && input.current.value.trim() !== meta.title) renameThread(meta.id, input.current.value);
    setRenaming(false);
  };

  const changesLabel = changes !== null ? `${changes} ${changes === 1 ? "file" : "files"} changed` : undefined;
  const tabsLabel = `${browserTabs} ${browserTabs === 1 ? "tab" : "tabs"} open`;

  return (
    // The header drags the window, where it has no title bar of Windows' own (its buttons, the title and the fields do not).
    <header className="thread-head" {...dragRegion(ownFrame)}>
      {narrow && <BackButton label="Back to the list" />}
      <ShowListButton />
      <nav className="crumbs" aria-label="Thread breadcrumb">
        <ProjectCrumb meta={meta} opens={opens} home={home} local={machine === undefined} machine={machine?.id ?? null} starts={starts} />
        <span className="crumb-slash" aria-hidden="true">
          /
        </span>
        {parent && (
          <>
            <button
              type="button"
              className="crumb crumb-parent"
              title={parent.meta.title}
              aria-label={`Open parent thread: ${parent.meta.title}`}
              onClick={() => selectThread(parent.meta.id)}
            >
              {parent.meta.title}
            </button>
            <span className="crumb-slash" aria-hidden="true">
              /
            </span>
          </>
        )}
        {renaming ? (
          <input
            ref={input}
            className="title-input"
            defaultValue={meta.title}
            aria-label="Thread title"
            onBlur={() => finish(true)}
            onKeyDown={(event) => {
              if (isImeEvent(event)) return;
              if (event.key === "Enter") finish(true);
              if (event.key === "Escape") finish(false);
            }}
          />
        ) : (
          // A click on the title opens the thread's menu (a chevron shows on hover); so do a right-click and the Menu key.
          <button
            ref={title}
            type="button"
            id="thread-title"
            className={`crumb-title ${menuShown ? "crumb-title-open" : ""}`}
            title={meta.title}
            aria-label={`Thread actions for ${meta.title}`}
            aria-haspopup="menu"
            aria-expanded={menuShown}
            data-thread-id={meta.id}
            // (`detail` is 0 for a click made with the keyboard: the menu starts on its first entry then.)
            onClick={(event) => showThreadMenu(event.detail === 0)}
            onDoubleClick={offered.change ? () => setRenaming(true) : undefined}
          >
            <h1>{meta.title}</h1>
            <Icon name="down" size={14} className="crumb-chevron" />
          </button>
        )}
        {meta.agent !== null && parent && <span className="crumb-tag">{meta.agent}</span>}
        {meta.archived && <span className="crumb-tag">Archived</span>}
        {meta.archived && offered.change && (
          <button type="button" className="chip crumb-unarchive" onClick={() => unarchiveThread(meta.id)}>
            Unarchive
          </button>
        )}
      </nav>
      <div className="head-tools">
        <HeadButton
          id="details-button"
          icon="details"
          pressed={detailsShown}
          dot={notesDot}
          title={notesDot ? "Toggle thread details (notes not read yet)" : "Toggle thread details"}
          onClick={onDetails}
        />
        {!meta.archived && canTerminal && offered.change && (
          <HeadButton
            id="terminal-button"
            icon="panel-bottom"
            pressed={terminalShown}
            count={terminals}
            countLabel={`${terminals} open`}
            title={`Toggle terminal drawer${hints ? " (Ctrl+`)" : ""}`}
            onClick={onTerminal}
          />
        )}
        {hasHelpers && (
          <HeadButton
            id="helpers-button"
            icon="users"
            pressed={helpersShown}
            count={activeHelpers}
            countLabel={
              helpersNeedsYou > 0
                ? `${activeHelpers} active, ${helpersNeedsYou} waiting for you`
                : `${activeHelpers} active`
            }
            dot={helpersNeedsYou > 0}
            title="Helpers & swarm overview"
            onClick={onHelpers}
          />
        )}
        {hasSideQuestion && (
          <HeadButton
            id="side-question-button"
            icon="chat"
            pressed={sideQuestionShown}
            title="Side question"
            onClick={onSideQuestion}
          />
        )}
        {/* A device that may only look sees the button too: it watches the AI's page. */}
        {hasBrowser && (
          <HeadButton
            id="browser-button"
            icon="globe"
            pressed={browserShown}
            count={browserTabs}
            countLabel={tabsLabel}
            title={browserHint(browserShown, hints)}
            onClick={onBrowser}
          />
        )}
        {/* Visible on look-only devices too so they can watch Computer Use live. */}
        {hasComputer && (
          <HeadButton
            id="computer-button"
            icon="monitor"
            pressed={computerShown}
            dot={computerActive}
            title={computerShown ? "Hide Computer Use pane" : "Open Computer Use pane"}
            onClick={onComputer}
          />
        )}
        {/* Connect's copy keeps the conversation only: what the thread changed is on its computer. */}
        {!copyRead && (
          <HeadButton
            id="changes-button"
            icon="file-diff"
            pressed={reviewing}
            count={changes}
            countLabel={changesLabel}
            title="Toggle changes panel"
            onClick={onReview}
          />
        )}
      </div>
      {remembering && (
        <MemoryDialog project={meta.project_dir} machine={machine?.id ?? null} onClose={() => setRemembering(false)} />
      )}
      {clearing && offered.change && clears && <ClearDialog thread={meta.id} />}
    </header>
  );
}

function NewThread() {
  const phase = useStore((state) => state.phase);
  const narrow = useNarrow();
  const ownFrame = useWindowFrame().own;
  return (
    <div className="new-thread-screen">
      {/* Where the window has no title bar of Windows' own: an empty top bar to drag it by (the page has no header here). */}
      {ownFrame && !narrow && <div className="new-thread-strip" {...dragRegion(true)} />}
      {/* (While the list is hidden: the way to show it again.) */}
      <div className="list-show-corner">
        <ShowListButton />
      </div>
      {narrow && (
        <header className="thread-head new-thread-head" {...dragRegion(ownFrame)}>
          <BackButton label="Back to the list" />
          <div className="thread-head-text">
            <h1>New thread</h1>
          </div>
        </header>
      )}
      <div className="new-thread-inner">
        <div className="hello">
          <Logo size={34} />
          <h1>What should we work on?</h1>
        </div>
        {phase === "starting" ? (
          <p className="starting">
            <Spinner /> Starting Octet…
          </p>
        ) : (
          // With no account anywhere, the box itself says so, with the way to Settings.
          <Composer thread={null} />
        )}
      </div>
    </div>
  );
}

function Thread({
  thread,
  reviewing,
  setReviewing,
}: {
  thread: ThreadSnapshot;
  reviewing: boolean;
  setReviewing: (open: boolean) => void;
}) {
  const { meta } = thread;
  const busy = meta.status === "running" || meta.status === "waiting_approval";
  const narrow = useNarrow();

  // The details card: beside the conversation where there is room (open unless closed in this window), else over it when asked.
  const chat = useRef<HTMLDivElement>(null);
  const [room, setRoom] = useState(0);
  useLayoutEffect(() => {
    const element = chat.current;
    if (!element) return;
    setRoom(element.clientWidth);
    if (typeof ResizeObserver === "undefined") return;
    let rafId = 0;
    const watch = new ResizeObserver(() => {
      if (rafId !== 0) return;
      rafId = requestAnimationFrame(() => {
        rafId = 0;
        setRoom(element.clientWidth);
      });
    });
    watch.observe(element);
    return () => {
      if (rafId !== 0) cancelAnimationFrame(rafId);
      watch.disconnect();
    };
  }, []);

  // Contextual Ctrl+F find-in-thread floating bar.
  const [findOpen, setFindOpen] = useState(false);
  const [findQuery, setFindQuery] = useState("");
  const [findIndex, setFindIndex] = useState(0);
  const [findMatches, setFindMatches] = useState<HTMLElement[]>([]);
  const findInputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    setFindOpen(false);
    setFindQuery("");
    setFindIndex(0);
    setFindMatches([]);
  }, [meta.id]);

  useEffect(() => {
    const onOpenFind = () => {
      setFindOpen(true);
      requestAnimationFrame(() => {
        findInputRef.current?.focus();
        findInputRef.current?.select();
      });
    };
    window.addEventListener("octet:thread-find", onOpenFind);
    return () => window.removeEventListener("octet:thread-find", onOpenFind);
  }, []);

  useEffect(() => {
    const clearHighlights = () => {
      const root = chat.current?.querySelector(".transcript");
      if (!root) return;
      for (const el of root.querySelectorAll(".find-match-active")) {
        el.classList.remove("find-match-active");
      }
    };
    if (!findOpen) {
      clearHighlights();
      setFindMatches([]);
      setFindIndex(0);
      return;
    }
    const q = findQuery.trim().toLowerCase();
    const root = chat.current?.querySelector(".transcript");
    if (!root || q === "") {
      clearHighlights();
      setFindMatches([]);
      setFindIndex(0);
      return;
    }
    const items = [...root.querySelectorAll<HTMLElement>(".item")].filter((el) =>
      (el.textContent ?? "").toLowerCase().includes(q),
    );
    setFindMatches(items);
    setFindIndex(0);
    clearHighlights();
    const first = items[0];
    if (first) {
      first.classList.add("find-match-active");
      first.scrollIntoView({ behavior: "smooth", block: "center" });
    }
    return clearHighlights;
  }, [findOpen, findQuery]);

  const stepFind = useCallback(
    (delta: 1 | -1) => {
      if (findMatches.length === 0) return;
      const next = (findIndex + delta + findMatches.length) % findMatches.length;
      for (const el of findMatches) el.classList.remove("find-match-active");
      const target = findMatches[next];
      if (target) {
        target.classList.add("find-match-active");
        target.scrollIntoView({ behavior: "smooth", block: "center" });
      }
      setFindIndex(next);
    },
    [findIndex, findMatches],
  );
  const beside = docks(room, narrow);
  const keptOpen = useSyncExternalStore(detailsOpen.subscribe, detailsOpen.get, () => true);
  const [over, setOver] = useState(false);
  useEffect(() => setOver(false), [beside, meta.id]);
  const cardOpen = beside ? keptOpen : over;
  const toggleCard = () => (beside ? keepDetails(!keptOpen) : setOver(!over));
  const closeCard = useCallback(() => setOver(false), []);
  // The Details button's dot: until "About this thread" has been unfolded on these notes (not merely the card opened).
  const notes = useStore((state) => threadNotes(state.transcripts[meta.id]).length);
  useSyncExternalStore(notesSeen.subscribe, notesSeen.get, notesSeen.get);
  const notesDot = notesUnseen(meta.id, notes);

  /** The other computer the thread is on, and what can be done with it from here. */
  const machine = useStore((state) => machineOf(state, meta.id));
  const machineAccounts = useStore((state) => accountsOf(state, machine?.id ?? null));
  const machineCaps = useStore((state) => (machine === undefined ? state.capabilities : (machine.capabilities ?? null)));
  const providerName = useStore(
    (state) =>
      state.info?.providers.find((entry) => entry.id === meta.target.provider)?.name ??
      state.catalog.find((entry) => entry.provider === meta.target.provider)?.name ??
      meta.target.provider,
  );
  const signedOut = useMemo(
    () => threadNeedsSignIn(meta, machineAccounts, machineCaps),
    [meta, machineAccounts, machineCaps],
  );
  const rights = useStore((state) => state.connect?.rights ?? null);
  const offered = offeredFor(machine, rights);
  /** Connect's copy of its computer is read: the conversation can be read, and continued elsewhere. */
  const copyRead = readsCopy(machine);
  const reached = machine === undefined || awayKind(machine) === null;
  const review = useReview(meta.id, busy, reviewing, cardOpen && !copyRead && reached);
  const reviewed = useMemo(() => (review.diff ? reviewFiles(review.diff) : null), [review.diff]);
  const changesKnown = useMemo<ChangesKnown>(
    () =>
      reviewed === null
        ? NOTHING_KNOWN
        : {
            files: reviewed.length,
            added: reviewed.reduce((sum, entry) => sum + (entry.diff?.added ?? 0), 0),
            removed: reviewed.reduce((sum, entry) => sum + (entry.diff?.removed ?? 0), 0),
          },
    [reviewed],
  );
  const terminalShown = useStore((state) => state.terminalsShown[meta.id] === true) && !meta.archived;
  const terminals = useStore((state) => state.terminals[meta.id]?.length ?? 0);
  const copyNote = machine !== undefined ? copyLine(machine) : null;
  const elsewhere = useDestinations(meta.id);
  const [continuing, setContinuing] = useState(false);
  // From a computer that is on, only as one more thing in the menu; never by a device that may only look there.
  const canContinue = elsewhere.length > 0 && !meta.archived && (copyRead || offered.change);
  // What an engine does not list is not offered (terminals it already has stay reachable).
  const canTerminal = useStore((state) => can(state, "terminals", state.home[meta.id])) || terminals > 0;

  const toggleTerminal = () => {
    if (!canTerminal || !offered.change) return;
    if (terminalShown) {
      showTerminals(meta.id, false);
      document.getElementById("terminal-button")?.focus();
    } else {
      focusTerminalSoon();
      // In the phone layout one full screen at a time: the terminal takes the place of the changes.
      if (narrow) {
        setReviewing(false);
        showBrowser(false);
        showComputer(false);
        showSideQuestion(false);
        showHelpersPane(false);
      }
      showTerminals(meta.id, true);
    }
  };
  // Ctrl+` shows and hides the terminals, as in the editors people know.
  const onShortcut = useRef(toggleTerminal);
  onShortcut.current = toggleTerminal;
  const archived = meta.archived;

  // The thread's browser: its tabs are asked for when the thread is shown, and again on every new connection.
  const browsing = useStore((state) => state.browsing) && !archived;
  const browserTabs = useStore((state) => browserOf(state, meta.id).tabs.length);
  const browserHeard = useStore((state) => browserOf(state, meta.id).heard);
  const capable = useStore((state) => canBrowse(state, meta.id));
  const connection = useStore((state) => connectionOf(state, meta.id));
  const hasBrowser = browserButton({ capable, tabs: browserTabs, archived });
  useEffect(() => {
    if (!archived && capable && reached && browserHeard !== connection) void loadBrowser(meta.id);
  }, [meta.id, archived, capable, reached, connection, browserHeard]);

  // On the computer itself the AI acts directly on your real screen (no viewer
  // pane to go into). Keep the live viewer pane when watching a remote computer
  // from your phone or another device over Octet Connect.
  const computerShown = useStore((state) => state.computerOpen) && !archived;
  const hasComputer =
    useStore((state) => canComputerUse(state, meta.id)) && !archived && (machine !== undefined || !atTheComputer());
  const computerState = useStore((state) => computerOf(state, meta.id));
  const computerHolder = computerState.state?.holder ?? "idle";
  useEffect(() => {
    if (hasComputer && reached && computerState.heard !== connection) void loadComputerState(meta.id);
  }, [meta.id, hasComputer, reached, connection, computerState.heard]);
  const toggleComputer = () => {
    if (!hasComputer) return;
    if (computerShown) {
      showComputer(false);
      document.getElementById("computer-button")?.focus();
    } else {
      if (narrow && terminalShown) showTerminals(meta.id, false);
      showComputer(true);
    }
  };
  const closeComputer = useCallback(() => {
    showComputer(false);
    document.getElementById("computer-button")?.focus();
  }, []);
  const toggleBrowser = () => {
    if (!hasBrowser) return;
    if (browsing) {
      showBrowser(false);
      document.getElementById("browser-button")?.focus();
    } else showBrowser(true);
  };
  const onBrowserShortcut = useRef(toggleBrowser);
  onBrowserShortcut.current = toggleBrowser;

  useEffect(() => {
    if (archived) return;
    const onKey = (event: KeyboardEvent) => {
      if (matchesShortcut(event, "toggle_terminal")) {
        event.preventDefault();
        onShortcut.current();
      }
      // Shows and hides the browser (also from inside its page).
      if (matchesShortcut(event, "toggle_browser")) {
        event.preventDefault();
        onBrowserShortcut.current();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [archived]);

  const threads = useStore((state) => state.threads);
  const helpers = useMemo(() => helperRollup(threads, meta.id), [threads, meta.id]);
  const hasHelpers = helpers.total > 0;
  const activeHelpers = helpers.active;
  const helpersNeedsYou = helpers.asks + helpers.input;
  const helpersPaneShown = useStore((state) => state.helpersPaneOpen);
  const toggleHelpers = () => {
    if (helpersPaneShown) {
      showHelpersPane(false);
      document.getElementById("helpers-button")?.focus();
    } else {
      if (narrow && terminalShown) showTerminals(meta.id, false);
      showHelpersPane(true);
    }
  };
  const closeHelpers = useCallback(() => {
    showHelpersPane(false);
    document.getElementById("helpers-button")?.focus();
  }, []);

  const sideQuestionShown = useStore((state) => state.sideQuestionOpen) && !archived;
  const hasSideQuestion = useStore((state) => canSideQuestion(state, thread)) && offered.change;
  const toggleSideQuestion = () => {
    if (!hasSideQuestion) return;
    if (sideQuestionShown) {
      showSideQuestion(false);
      document.getElementById("side-question-button")?.focus();
    } else {
      if (narrow && terminalShown) showTerminals(meta.id, false);
      showSideQuestion(true);
    }
  };
  const closeSideQuestion = () => {
    showSideQuestion(false);
    document.getElementById("side-question-button")?.focus();
  };
  const close = () => {
    setReviewing(false);
    document.getElementById("changes-button")?.focus();
  };
  const closeBrowser = () => {
    showBrowser(false);
    document.getElementById("browser-button")?.focus();
  };
  const sidePane = helpersPaneShown
    ? "helpers"
    : sideQuestionShown && hasSideQuestion
      ? "side-question"
      : computerShown && hasComputer
        ? "computer"
        : browsing
          ? "browser"
          : reviewing && !copyRead
            ? "review"
            : null;

  return (
    <div className="thread-view">
      <Header
        thread={thread}
        changes={review.diff ? review.diff.files.length : null}
        reviewing={reviewing}
        onReview={() => {
          // (And the changes the place of the terminal.)
          if (narrow && !reviewing && terminalShown) showTerminals(meta.id, false);
          setReviewing(!reviewing);
        }}
        terminals={terminals}
        terminalShown={terminalShown}
        canTerminal={canTerminal}
        onTerminal={toggleTerminal}
        browserShown={browsing}
        browserTabs={browserTabs}
        hasBrowser={hasBrowser}
        onBrowser={toggleBrowser}
        computerShown={computerShown}
        hasComputer={hasComputer}
        computerActive={computerHolder !== "idle"}
        onComputer={toggleComputer}
        sideQuestionShown={sideQuestionShown}
        hasSideQuestion={hasSideQuestion}
        onSideQuestion={toggleSideQuestion}
        helpersShown={helpersPaneShown}
        hasHelpers={hasHelpers}
        activeHelpers={activeHelpers}
        helpersNeedsYou={helpersNeedsYou}
        onHelpers={toggleHelpers}
        machine={machine}
        offered={offered}
        onContinue={canContinue ? () => setContinuing(true) : null}
        detailsShown={cardOpen}
        notesDot={notesDot}
        onDetails={toggleCard}
      />
      <div
        className={`thread-body ${sidePane === "review" ? "thread-body-review" : ""} ${sidePane === "browser" ? "thread-body-browser" : ""} ${sidePane === "computer" ? "thread-body-computer" : ""} ${sidePane === "side-question" ? "thread-body-side-question" : ""} ${sidePane === "helpers" ? "thread-body-helpers" : ""}`}
      >
        <div className={`thread-chat ${beside && cardOpen ? "thread-chat-beside" : ""}`} ref={chat}>
          {findOpen && (
            <div className="thread-find-bar" role="search" aria-label="Find in thread">
              <Icon name="search" size={13} className="thread-find-icon" />
              <input
                ref={findInputRef}
                type="search"
                className="thread-find-input"
                placeholder="Find in thread…"
                value={findQuery}
                onChange={(event) => setFindQuery(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === "Escape") {
                    event.preventDefault();
                    setFindOpen(false);
                  } else if (event.key === "Enter") {
                    event.preventDefault();
                    stepFind(event.shiftKey ? -1 : 1);
                  }
                }}
              />
              <span className="thread-find-count" aria-live="polite">
                {findQuery.trim() === ""
                  ? ""
                  : findMatches.length === 0
                    ? "0 / 0"
                    : `${findIndex + 1} / ${findMatches.length}`}
              </span>
              <IconButton
                icon="up"
                size={13}
                label="Previous match"
                disabled={findMatches.length === 0}
                onClick={() => stepFind(-1)}
              />
              <IconButton
                icon="down"
                size={13}
                label="Next match"
                disabled={findMatches.length === 0}
                onClick={() => stepFind(1)}
              />
              <IconButton icon="x" size={13} label="Close find bar" onClick={() => setFindOpen(false)} />
            </div>
          )}
          {copyNote !== null && (
            <div className="copy-line" role="note">
              <span className="dot dot-away" aria-hidden="true" />
              <span className="copy-line-text">{copyNote}</span>
              {canContinue && (
                <Button size="small" onClick={() => setContinuing(true)}>
                  Continue on…
                </Button>
              )}
            </div>
          )}
          <Transcript
            thread={thread}
            machine={machine?.id ?? null}
            here={offered.here}
            change={offered.change}
            away={machine !== undefined ? awayConversation(machine) : null}
          />
          <div className="thread-foot">
            {/* Waiting to carry on by itself: at the end of the conversation, over the message box. */}
            {signedOut !== null ? (
              <section className="wait-card" aria-label="Signed out">
                <div className="wait-card-box">
                  <div className="wait-card-head">
                    <Icon name="user" size={15} />
                    <span className="wait-card-title">Signed out</span>
                  </div>
                  <p className="wait-card-text">
                    {signedOut.waiting?.message.trim() ||
                      `${providerName} (${signedOut.label}) is signed out. Sign in again to carry on.`}
                  </p>
                  <p className="wait-card-when">
                    Messages you send meanwhile will wait and go through once you sign in.
                  </p>
                  {offered.change && (
                    <div className="wait-card-actions">
                      <Button
                        kind="primary"
                        size="small"
                        disabled={!offered.send}
                        onClick={() =>
                          void signIn(signedOut.provider, false, {
                            machine: machine?.id ?? null,
                            again: signedOut.accountId,
                          })
                        }
                      >
                        Sign in again
                      </Button>
                      {signedOut.waiting !== null && (
                        <Button
                          kind="quiet"
                          size="small"
                          title="Dismiss this signed-out wait"
                          disabled={!offered.send}
                          onClick={() => void cancelWait(meta.id)}
                        >
                          Cancel
                        </Button>
                      )}
                    </div>
                  )}
                </div>
              </section>
            ) : (
              <WaitCard thread={meta.id} change={offered.change} reached={offered.send} />
            )}
            {offered.change || (copyRead && rights !== "look") ? (
              <Composer thread={thread} />
            ) : (
              // A device that may only look is offered nothing that changes something there.
              // (The AI's open question is shown, its options too, but it is answered elsewhere.)
              <>
                <div className="question-look">
                  <QuestionPanel thread={meta.id} answerable={false} why={ANSWER_ELSEWHERE} />
                </div>
                <p className="look-note" role="note">
                  {lookOnly(machine?.name ?? "that computer")}
                </p>
              </>
            )}
          </div>
          <DetailsCard
            thread={thread}
            open={cardOpen}
            mode={beside ? "beside" : "over"}
            changes={changesKnown}
            diff={review.diff}
            problem={review.error}
            onOpenChanges={() => {
              if (narrow && terminalShown) showTerminals(meta.id, false);
              setReviewing(true);
            }}
            onOpenHelpers={() => {
              if (narrow && terminalShown) showTerminals(meta.id, false);
              showHelpersPane(true);
            }}
            onClose={closeCard}
          />
        </div>
        {sidePane === "review" && <ReviewPane thread={thread} review={review} offered={offered} onClose={close} />}
        {/* (A pane of its own per thread: what was typed in the address of one is not shown in another's.) */}
        {sidePane === "browser" && <BrowserPane key={meta.id} thread={thread} onClose={closeBrowser} />}
        {sidePane === "computer" && <ComputerPane key={meta.id} thread={thread} onClose={closeComputer} />}
        {sidePane === "side-question" && <SideQuestionPane key={meta.id} thread={thread} onClose={closeSideQuestion} />}
        {sidePane === "helpers" && <HelpersPane key={meta.id} thread={thread} offered={offered} onClose={closeHelpers} />}
      </div>
      {terminalShown && offered.change && <TerminalPane thread={meta.id} />}
      {continuing && <ContinueDialog thread={meta.id} onClose={() => setContinuing(false)} />}
    </div>
  );
}

export function ThreadView() {
  const selected = useStore((state) => state.selected);
  const thread = useStore((state) => (state.selected !== null ? state.threads[state.selected] : undefined));
  /** The changes stay open while moving between threads (not once the thread view is left for Settings or the automations). */
  const reviewing = useStore((state) => state.reviewing);
  useEffect(
    () => () => {
      setReviewing(false);
      showBrowser(false);
      showComputer(false);
      showSideQuestion(false);
      showHelpersPane(false);
    },
    [],
  );
  if (selected === null || thread === undefined) return <NewThread />;
  return <Thread thread={thread} reviewing={reviewing} setReviewing={setReviewing} />;
}
