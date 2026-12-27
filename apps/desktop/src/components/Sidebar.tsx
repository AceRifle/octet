// The list of threads: a card for each, the one that changed last on top (or
// under each project's folder), the pinned ones first; and the search that
// takes the list's place while typing. lib/threadlist.ts has what a card says.

import {
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type CSSProperties,
  type KeyboardEvent,
} from "react";

import { toLookAt, toLookAtWords } from "../lib/automations";
import { CARRY_ON, notWaiting, rowMark, rowWords, threadNeedsSignIn } from "../lib/carryon";
import { agoShort, pathShown, STATUS_WORD } from "../lib/format";
import { isImeEvent } from "../lib/ime";
import { groupThreads, markedParts, SEARCH_MIN, type ThreadRowData } from "../lib/library";
import {
  ALL,
  awayInList,
  filterChoices,
  groupMachine,
  HERE,
  lineUp,
  markFor,
  readsCopy,
  runChoices,
  threadsShown,
  type FilterChoice,
  type Found,
  type FoundHit,
} from "../lib/machines";
import {
  accountsOf,
  askForFolder,
  asksQuestion,
  canProjectRelocate,
  chooseListArrange,
  chooseMachineFilter,
  chooseSearchArchived,
  chooseShowArchived,
  getState,
  isUnread,
  loadArchived,
  machineFilterNow,
  moveThreadProject,
  newConversation,
  newThread,
  noneOn,
  openAutomations,
  openHit,
  openProjects,
  changesProjects,
  pinnedKeys,
  projectGone,
  projectNameOf,
  showsProjects,
  openSettings,
  phoneTrying,
  remember,
  remembered,
  searchEverywhere,
  selectThread,
  standInFolders,
  standInName,
  standInOf,
  useSay,
  useStore,
  waitingShown,
  type State,
} from "../lib/store";
import { useKeyHints, useNarrow } from "../lib/narrow";
import { isOwnFolder, NO_PROJECT } from "../lib/noproject";
import { FOLDER_NOT_FOUND, NO_FOLDER_TITLE, pinKey, pinnedGroupsFirst } from "../lib/projectpages";
import { addRecentSearch, clearRecentSearches, readRecentSearches, removeRecentSearch } from "../lib/recentsearches";
import { openMenuAt } from "./ContextMenu";
import { atTheComputer, onPhone } from "../lib/phone";
import { branchTitle } from "../lib/pullrequests";
import {
  ARRANGE_CHOICES,
  cardState,
  helperRollup,
  hideList,
  latestFirst,
  listArrange,
  listHidden,
  projectMark,
  providerWord,
  type Arrange,
  type CardState,
} from "../lib/threadlist";
import { GETTING_THREADS, listLine, NOT_HELD, Together, type Held } from "../lib/together";
import type { ThreadSnapshot } from "../lib/types";
import { dragRegion, useWindowFrame } from "../lib/windowframe";
import { ImportDialog } from "./ImportDialog";
import { FolderBrowser } from "./Pickers";
import { PhoneUpdate } from "./PhoneParts";
import { ProviderIcon } from "./ProviderIcon";
import { PullRequestMark } from "./PullRequest";
import { Choice, Icon, IconButton, Logo, Popover, Spinner, type IconName } from "./ui";
import { UsageCardButton, useUsageCheck } from "./UsageCard";

/** The search field's id: `Ctrl Shift F` anywhere in the window puts the keyboard there (`Ctrl K` is the command palette). */
export const SEARCH_FIELD = "thread-search";

// ───────────────────────── hiding the list ─────────────────────────

/** Whether the list is hidden (`Ctrl+B`; never in the phone layout, where the list is a screen of its own). */
export function useListHidden(): boolean {
  const hidden = useSyncExternalStore(listHidden.subscribe, listHidden.get, () => false);
  const narrow = useNarrow();
  return hidden && !narrow;
}

/** In the header of the page beside the list: the button that shows the list again, while it is hidden. */
export function ShowListButton() {
  const hidden = useListHidden();
  const hints = useKeyHints();
  if (!hidden) return null;
  return (
    <IconButton
      icon="sidebar"
      size={16}
      label={`Show the list of threads${hints ? " (Ctrl+B)" : ""}`}
      className="list-show"
      onClick={() => hideList(false)}
    />
  );
}

// ───────────────────────── a card ─────────────────────────

/** A project's mark: the first two letters of its folder's name on its colour; a dashed square for "No project". */
export function ProjectBadge({ name, none }: { name: string; none: boolean }) {
  if (none) return <Icon name="no-project" size={15} className="project-mark-none" />;
  const { letters, hue } = projectMark(name);
  return (
    <span className="project-mark" style={{ "--mark": `var(--mark-${hue})` } as CSSProperties} aria-hidden="true">
      {letters}
    </span>
  );
}

/** The icon of each state at a card's right end (T3 Code's: a dashed ring while working, a shield for an OK …). */
const STATE_ICON: Readonly<Record<CardState["mark"], IconName>> = {
  running: "working",
  waiting: "waiting",
  asks: "shield-question",
  // (T3 Code's "Input": a speech bubble with a question mark.)
  input: "message-circle-question",
  failed: "circle-alert",
  unread: "done",
};

/** A thread's state at the right end of its card, in its colour; else how long ago it changed. */
function CardEnd({ state, time }: { state: CardState | null; time: string }) {
  if (state === null) return <span className="thread-time">{time}</span>;
  const icon: IconName = state.mark === "unread" && state.words === "Stopped" ? "stop" : STATE_ICON[state.mark];
  return (
    <span className={`card-state card-state-${state.mark}`}>
      <Icon name={icon} size={16} className={state.mark === "waiting" ? "thread-waiting-mark" : undefined} />
      <span className="card-state-words">{state.words}</span>
    </span>
  );
}

function PinMark() {
  return (
    <span className="card-pin" role="img" aria-label="Pinned" title="Pinned to the top">
      <Icon name="pin" size={11} />
    </span>
  );
}

function MutedMark() {
  return (
    <span className="card-pin" role="img" aria-label="Alerts muted" title="Alerts muted for this thread">
      <Icon name="bellOff" size={11} />
    </span>
  );
}

/** A project's folder is gone (its engine says): a small mark in the warning colour, its words as the title. */
export function MissingMark({ size = 12 }: { size?: number }) {
  return (
    <span className="project-missing-mark" role="img" aria-label={FOLDER_NOT_FOUND} title={FOLDER_NOT_FOUND}>
      <Icon name="alert" size={size} />
    </span>
  );
}

/**
 * One thread in the list. `withProject`: its project is named on its first
 * line (not so under its project's heading: then the time or state moves to
 * the title's line). A sub-agent's thread (`depth` 1 and up) is one compact
 * line under its parent's card. `onOpen`: what a click does instead of
 * opening it by its id (an archived thread of a project's page).
 */
export function ThreadCard({
  thread,
  depth,
  now,
  withProject,
  machine: threadMachine,
  onOpen,
}: {
  thread: ThreadSnapshot;
  depth: number;
  now: number;
  withProject: boolean;
  /** The computer this thread lives on when it is not yet in `state.home` (e.g. an archived thread). */
  machine?: string | null;
  onOpen?: () => void;
}) {
  const selected = useStore((state) => state.view === "chat" && state.selected === thread.meta.id);
  const unread = useStore((state) => isUnread(state, thread.meta.id));
  // A thread of another computer says which, and is greyed while that one is off or out of reach.
  const home = useStore((state) => state.home);
  const machines = useStore((state) => state.machines);
  const effectiveHome = useMemo(
    () => (threadMachine != null && !(thread.meta.id in home) ? { ...home, [thread.meta.id]: threadMachine } : home),
    [home, threadMachine, thread.meta.id],
  );
  // (On a phone the threads of the machine that stands in carry its name too.)
  const standIn = useStore(standInOf);
  const mark = markFor(thread.meta.id, effectiveHome, machines, standIn);
  const away = mark?.away ?? null;
  /** Read from what Connect kept of its computer: the mark's sentence says so already. */
  const copy = readsCopy(machines[effectiveHome[thread.meta.id] ?? ""]);
  const { meta } = thread;
  /** It waits to carry on by itself: a quiet mark and when, never the look of a failure. */
  const waiting = useStore((state) => waitingShown(state, meta.id));
  /** The AI's question with choices waits for an answer: "Input", not "Approval" (the status is the same). */
  // (The thread's meta says so first, also for one never opened here; else its open question.)
  const asking = useStore((state) => asksQuestion(state, meta.id, meta));
  const shows = rowMark(meta, waiting, unread, asking);
  const waitWords = waiting !== null ? rowWords(waiting, now) : null;
  const compacting = meta.status === "running" && meta.compacting_since != null;
  const sub = depth > 0;
  const threads = useStore((all) => all.threads);
  const helpers = useMemo(() => (sub ? null : helperRollup(threads, meta.id)), [sub, threads, meta.id]);
  const state = cardState(shows, waiting, now, meta.last_stop, compacting, helpers);
  const helperParts: string[] = [];
  if (helpers !== null && helpers.active > 0) {
    if (helpers.running > 0) {
      helperParts.push(helpers.running === 1 ? "1 helper working" : `${helpers.running} helpers working`);
    }
    const helperNeeds = helpers.asks + helpers.input;
    if (helperNeeds > 0) {
      helperParts.push(helperNeeds === 1 ? "1 helper needs you" : `${helperNeeds} helpers need you`);
    }
  }
  const helperNote = helperParts.length > 0 ? `, ${helperParts.join(", ")}` : "";
  const pinned = meta.pinned === true && meta.parent === null && !meta.archived;
  const muted = meta.muted === true && meta.parent === null && !meta.archived;
  /** The branch it works on and that branch's pull request, as its engine knows them (else its copy's branch). */
  const git = useStore((all) => all.threadGit[meta.id]);
  const pullRequest = git?.pull_request ?? null;
  const branch = git?.branch ?? meta.workspace?.branch ?? null;
  const catalogName = useStore(
    (all) => all.catalog.find((entry) => entry.provider === meta.target.provider)?.name ?? null,
  );
  /** Who does the work: an agent's name, else the provider in a word. */
  const who = meta.agent ?? providerWord(meta.target.provider, catalogName);
  const automated = typeof meta.automation === "string" && meta.automation !== "";
  const time = agoShort(meta.updated_at, now);
  /** Its computer, for the name of its project there. */
  const on = effectiveHome[meta.id] ?? null;
  const projectName = useStore((all) => (meta.no_project === true ? NO_PROJECT : projectNameOf(all, meta.project_dir, on)));
  const folderGone = useStore((all) => meta.no_project !== true && projectGone(all, meta.project_dir, on));
  const head = withProject && !sub;
  /** The third line: the branch and the pull request; under a project's heading the provider too. */
  const foot = !sub && (branch !== null || pullRequest !== null || !withProject);

  const machineTag = mark !== null && <span className="thread-machine">{mark.name}</span>;
  /** At the right end: an agent's name, the automation's clock, and the provider's mark (T3 Code's provider at a card's end). */
  const whoWords = (
    <span className="card-provider" title={meta.agent !== null ? `${meta.agent} · ${providerWord(meta.target.provider, catalogName)}` : who}>
      {meta.agent !== null && <span className="card-who">{meta.agent}</span>}
      {automated && (
        <span className="thread-clock" role="img" aria-label="Started by an automation" title="Started by an automation">
          <Icon name="clock" size={12} />
        </span>
      )}
      <ProviderIcon provider={meta.target.provider} name={catalogName} size={14} title={who} />
    </span>
  );
  const classes = [
    "thread-card",
    selected ? "thread-card-selected" : "",
    unread ? "thread-card-unread" : "",
    // (One asking for an OK stands out, as one not looked at does: its title does not recede.)
    state?.mark === "asks" || state?.mark === "input" ? "thread-card-asks" : "",
    away !== null ? "thread-card-away" : "",
    sub ? "thread-card-sub" : "",
  ]
    .filter(Boolean)
    .join(" ");
  const canRelocate = useStore((all) => canProjectRelocate(all, meta.id));
  const draggable =
    !sub &&
    !meta.archived &&
    meta.parent === null &&
    meta.workspace == null &&
    meta.status !== "running" &&
    meta.status !== "waiting_approval" &&
    canRelocate;

  return (
    // A click anywhere on the card opens the thread; the keyboard and a screen reader use its button.
    // (What a right-click on it offers: the thread's menu, see ContextMenu.)
    <div
      className={classes}
      style={sub ? { marginLeft: 14 * depth } : undefined}
      data-thread-id={meta.id}
      draggable={draggable || undefined}
      onDragStart={
        draggable
          ? (event) => {
              event.dataTransfer.setData("application/x-octet-thread", meta.id);
              event.dataTransfer.effectAllowed = "move";
            }
          : undefined
      }
      onClick={() => (onOpen !== undefined ? onOpen() : selectThread(meta.id))}
    >
      <button
        type="button"
        className={`thread-row ${selected ? "thread-row-selected" : ""} ${unread ? "thread-row-unread" : ""} ${away !== null ? "thread-row-away" : ""}`}
        aria-current={selected ? "page" : undefined}
        title={
          away !== null
            ? `${meta.title} — ${away}${copy ? "" : " You can read what this window has of it."}`
            : `${meta.title} — ${mark !== null ? `on ${mark.name}, ` : ""}${shows === "waiting" && waitWords !== null ? waitWords : compacting ? "compacting" : STATUS_WORD[meta.status]}${helperNote}${unread ? ", not looked at yet" : ""}`
        }
      >
        {head && (
          <span className="card-line card-head">
            <ProjectBadge name={projectName} none={meta.no_project === true} />
            <span className="card-project">{projectName}</span>
            {folderGone && <MissingMark size={11} />}
            {machineTag}
            {pinned && <PinMark />}
            {muted && <MutedMark />}
            <CardEnd state={state} time={time} />
          </span>
        )}
        <span className="card-line card-title-line">
          <span className="thread-title">{meta.title}</span>
          {!head && machineTag}
          {!head && pinned && <PinMark />}
          {!head && muted && <MutedMark />}
          {sub && <ProviderIcon provider={meta.target.provider} name={catalogName} size={12} title={who} className="card-sub-provider" />}
          {!head && <CardEnd state={state} time={time} />}
          {head && !foot && whoWords}
        </span>
      </button>
      {foot && (
        <div className="card-line card-foot">
          {branch !== null && (
            <span className="card-branch" title={branchTitle(branch, meta.workspace?.path ?? null, false)}>
              {meta.workspace != null && <Icon name="copy" size={11} className="card-copy" />}
              <span className="card-branch-name">{branch}</span>
            </span>
          )}
          {pullRequest !== null && <PullRequestMark pr={pullRequest} words="number" className="card-pr" />}
          <span className="card-gap" />
          {whoWords}
        </div>
      )}
    </div>
  );
}

/** The cards of some rows: a thread and its sub-agents under it. */
function Cards({ rows, now, withProject }: { rows: readonly ThreadRowData[]; now: number; withProject: boolean }) {
  return (
    <>
      {rows.map(({ thread, depth }) => (
        <ThreadCard key={thread.meta.id} thread={thread} depth={depth} now={now} withProject={withProject} />
      ))}
    </>
  );
}

// ───────────────────────── search ─────────────────────────

function Snippet({ text, query }: { text: string; query: string }) {
  return (
    <>
      {markedParts(text, query).map((part, index) =>
        part.marked ? <mark key={index}>{part.text}</mark> : <span key={index}>{part.text}</span>,
      )}
    </>
  );
}

/** Which computer a search result is on: its name, and whether it is read from Connect's copy. */
export function HitMark({ machine }: { machine: string | null }) {
  const other = useStore((state) => (machine === null ? undefined : state.machines[machine]));
  // On a phone a hit of the machine that stands in is named as well.
  const standIn = useStore(standInOf);
  const there = other ?? (machine === null && standIn !== null ? standIn : undefined);
  if (there === undefined) return null;
  const copy = readsCopy(there);
  return (
    <span
      className={`thread-machine ${copy ? "search-hit-copy" : ""}`}
      title={copy ? `${there.name} is not on right now. This is from what Connect kept of its conversations.` : `On ${there.name}`}
    >
      {there.name}
    </span>
  );
}

/** The project a search result's thread works in, by its name: "No project" for a folder of its own. */
function HitProject({ hit }: { hit: FoundHit }) {
  const none = isOwnFolder(hit.project_dir, hit.thread);
  const name = useStore((state) => (none ? NO_PROJECT : projectNameOf(state, hit.project_dir, hit.machine ?? null)));
  return (
    <>
      <ProjectBadge name={name} none={none} />
      <span className="card-project search-hit-project">{name}</span>
    </>
  );
}

/** What the computers found, in place of the thread list: a card for each. */
function Results({
  query,
  found,
  problem,
  active,
  now,
  onOpen,
}: {
  query: string;
  /** `null`: nothing has answered yet. */
  found: Found | null;
  problem: string | null;
  active: number;
  now: number;
  onOpen: (hit: FoundHit) => void;
}) {
  if (problem !== null) {
    return (
      <p className="sidebar-empty" role="alert">
        {problem}
      </p>
    );
  }
  const hits = found?.hits ?? [];
  const waiting = found === null || found.waiting > 0;
  // Each computer that could not be asked says so once, under what the others found.
  const failed =
    found !== null && found.failed.length > 0 ? (
      <ul className="search-failed" aria-label="Not searched">
        {found.failed.map((line) => (
          <li key={line}>{line}</li>
        ))}
      </ul>
    ) : null;
  if (hits.length === 0) {
    return (
      <>
        {waiting ? (
          <p className="sidebar-empty">
            <Spinner size={11} /> Searching…
          </p>
        ) : (
          <p className="sidebar-empty">Nothing found for “{query.trim()}”</p>
        )}
        {failed}
      </>
    );
  }
  return (
    <>
      <ul className="search-results" id="search-results" aria-label="Search results">
        {hits.map((hit, index) => {
          return (
            <li key={`${hit.machine ?? "here"}:${hit.thread}:${hit.seq ?? "title"}`}>
              <button
                type="button"
                className={`search-hit ${index === active ? "search-hit-active" : ""}`}
                // The keyboard stays in the search field; the arrow keys move through the results.
                tabIndex={-1}
                ref={index === active ? (element) => element?.scrollIntoView({ block: "nearest" }) : undefined}
                data-thread-id={hit.thread}
                onClick={() => onOpen(hit)}
              >
                <span className="card-line card-head">
                  <HitProject hit={hit} />
                  <HitMark machine={hit.machine} />
                  <span className="thread-time">{agoShort(hit.ts, now)}</span>
                </span>
                <span className="card-line card-title-line">
                  <span className="search-hit-title">
                    <Snippet text={hit.title} query={query} />
                  </span>
                </span>
                {/* A hit in the title has nothing more to show than the title. */}
                {typeof hit.seq === "number" && (
                  <span className="search-hit-snippet">
                    <Snippet text={hit.snippet} query={query} />
                  </span>
                )}
              </button>
            </li>
          );
        })}
      </ul>
      {waiting && (
        <p className="search-waiting">
          <Spinner size={11} /> Still searching…
        </p>
      )}
      {failed}
    </>
  );
}

// ───────────────────────── the tools beside the search ─────────────────────────

/** "Show": whose threads are listed, how they are arranged, and bringing in a chat. */
function ShowMenu({
  choices,
  filter,
  arrange,
  onArrange,
  showArchived,
  onShowArchived,
  onBringIn,
}: {
  choices: readonly FilterChoice[];
  filter: string;
  arrange: Arrange;
  onArrange: (arrange: Arrange) => void;
  showArchived: boolean;
  onShowArchived: (show: boolean) => void;
  onBringIn: (() => void) | null;
}) {
  /** Something other than what the list shows at first is chosen. */
  const changed = filter !== ALL || arrange !== "latest" || showArchived;
  return (
    <Popover
      width={280}
      button={({ open, toggle }) => (
        <IconButton
          icon="filter"
          size={15}
          label="Show"
          className={`list-tool ${open ? "list-tool-open" : ""} ${changed ? "list-tool-on" : ""}`}
          aria-expanded={open}
          onClick={toggle}
        />
      )}
    >
      {(close) => (
        <div className="panel show-panel">
          {/* Only with another computer: this computer's threads, another's, or all of them. */}
          {choices.length > 0 && (
            <>
              <p className="panel-title">Computer</p>
              <div className="panel-list" role="group" aria-label="Whose threads are listed">
                {choices.map((choice) => (
                  <Choice
                    key={choice.id}
                    title={
                      <span className="show-machine">
                        {choice.away && <span className="dot dot-away" aria-hidden="true" />}
                        {choice.label}
                      </span>
                    }
                    detail={choice.away ? choice.title : undefined}
                    selected={filter === choice.id}
                    onClick={() => {
                      chooseMachineFilter(choice.id);
                      close();
                    }}
                  />
                ))}
              </div>
            </>
          )}
          <p className="panel-title">Arrange</p>
          <div className="panel-list" role="group" aria-label="How the threads are arranged">
            {ARRANGE_CHOICES.map((choice) => (
              <Choice
                key={choice.value}
                title={choice.label}
                selected={arrange === choice.value}
                onClick={() => {
                  onArrange(choice.value);
                  close();
                }}
              />
            ))}
          </div>
          <p className="panel-title">Archive</p>
          <div className="panel-list" role="group" aria-label="Archived threads">
            <Choice
              title="Show archived threads"
              selected={showArchived}
              onClick={() => {
                onShowArchived(!showArchived);
                close();
              }}
            />
          </div>
          {/* The chats are files of a computer: a phone has none to bring in. */}
          {onBringIn !== null && (
            <div className="panel-foot">
              <button
                type="button"
                className="show-bring"
                title="Bring in a chat from Claude Code or Codex"
                onClick={() => {
                  close();
                  onBringIn();
                }}
              >
                <Icon name="bring" size={14} />
                Bring in a chat…
              </button>
            </div>
          )}
        </div>
      )}
    </Popover>
  );
}

/**
 * A new thread in a folder: the folder chooser first. On a computer its own
 * window; on a phone the folders of the computer that stands in.
 */
function NewInFolder() {
  const standIn = useStore(standInOf);
  const label = "New thread in a folder…";
  if (atTheComputer()) {
    return (
      <IconButton
        icon="folder-plus"
        size={15}
        label={label}
        className="list-tool"
        onClick={() => void askForFolder().then((folder) => folder !== null && newThread(folder))}
      />
    );
  }
  if (standIn === null) return null;
  return (
    <Popover
      width={420}
      align="end"
      button={({ open, toggle }) => (
        <IconButton
          icon="folder-plus"
          size={15}
          label={label}
          className={`list-tool ${open ? "list-tool-open" : ""}`}
          aria-expanded={open}
          onClick={toggle}
        />
      )}
    >
      {(close) => {
        const there = standInFolders(getState());
        return there === null ? null : <FolderBrowser machine={there} onUse={(folder) => newThread(folder)} onClose={close} />;
      }}
    </Popover>
  );
}

// ───────────────────────── a project's heading ─────────────────────────

/**
 * The heading of a project's threads: its mark and name (the person's name
 * for it, else its folder's), the computer it is on, its menu ("…", as a
 * right-click) and a new thread there ("+", not when its folder is gone).
 */
function GroupHead({
  project,
  none,
  where,
  starts,
  closed,
  home,
  homeShort,
  onToggle,
}: {
  project: string;
  none: boolean;
  where: string | null;
  starts: boolean;
  closed: boolean;
  home: string | null;
  homeShort: boolean;
  onToggle: () => void;
}) {
  const name = useStore((state) => (none ? NO_PROJECT : projectNameOf(state, project, where)));
  const gone = useStore((state) => !none && projectGone(state, project, where));
  // (The Projects page is at the computer, in a wide window.)
  const narrow = useNarrow();
  const pages = useStore((state) => !none && showsProjects(state, where)) && atTheComputer() && !narrow;
  const change = useStore((state) => changesProjects(state, where));
  const relocate = useStore((state) => !none && where === null && canProjectRelocate(state, where) && changesProjects(state, where)) && atTheComputer();
  const machineName = useStore((state) => (where === null ? null : (state.machines[where]?.name ?? null)));
  const canDrop = useStore((state) => !none && !gone && canProjectRelocate(state, where));
  const [dropOver, setDropOver] = useState(false);
  const path = none ? "" : pathShown(project, home, homeShort);
  return (
    <header
      className={`project-head ${gone ? "project-head-gone" : ""} ${dropOver ? "project-head-drop-over" : ""}`}
      onDragOver={
        canDrop
          ? (event) => {
              if (!event.dataTransfer.types.includes("application/x-octet-thread")) return;
              event.preventDefault();
              event.dataTransfer.dropEffect = "move";
              if (!dropOver) setDropOver(true);
            }
          : undefined
      }
      onDragLeave={canDrop ? () => setDropOver(false) : undefined}
      onDrop={
        canDrop
          ? (event) => {
              setDropOver(false);
              const tid = event.dataTransfer.getData("application/x-octet-thread");
              if (!tid) return;
              event.preventDefault();
              const st = getState();
              const current = st.threads[tid];
              if (current !== undefined && (st.home[tid] ?? null) === where && current.meta.project_dir !== project) {
                void moveThreadProject(tid, project);
              }
            }
          : undefined
      }
      title={
        none
          ? "Threads that are just a conversation, each in an empty folder of its own"
          : gone
            ? `${FOLDER_NOT_FOUND}: ${path}`
            : path
      }
      // (What a right-click on the heading offers, see ContextMenu.)
      data-project={none ? "" : project}
      data-project-machine={where ?? ""}
      data-project-starts={starts && !gone ? "yes" : "no"}
      data-no-project={none ? "yes" : undefined}
      data-project-pages={pages ? "yes" : undefined}
      data-project-change={pages && change ? "yes" : undefined}
      data-project-missing={gone ? "yes" : undefined}
      data-project-relocate={relocate ? "yes" : undefined}
    >
      <button type="button" className="project-name" onClick={onToggle} aria-expanded={!closed}>
        <Icon name={closed ? "right" : "down"} size={13} className="project-chevron" />
        <ProjectBadge name={name} none={none} />
        <span className="project-label">{name}</span>
        {gone && <MissingMark />}
        {/* (A folder of another computer: the same name may be a folder here too.) */}
        {machineName !== null && <span className="thread-machine">{machineName}</span>}
      </button>
      {(pages || relocate) && (
        <IconButton
          icon="ellipsis"
          size={14}
          label="Project actions"
          className="project-more"
          onClick={(event) => openMenuAt(event.currentTarget)}
        />
      )}
      {starts && (
        <IconButton
          icon="plus"
          size={14}
          label={
            gone
              ? NO_FOLDER_TITLE
              : none
                ? where === null
                  ? "New thread without a project"
                  : `New thread without a project on ${machineName ?? "that computer"}`
                : where === null
                  ? `New thread in ${name}`
                  : `New thread in ${name} on ${machineName ?? "that computer"}`
          }
          className={`project-add ${gone ? "project-add-off" : ""}`}
          aria-disabled={gone ? true : undefined}
          onClick={() => {
            if (gone) return;
            if (none) newConversation(where);
            else newThread(project, where);
          }}
        />
      )}
    </header>
  );
}

// ───────────────────────── a phone's start ─────────────────────────

/** The start of the list on a phone (`together.ts`), for the life of the page. */
const listStart = new Together();

/**
 * On a phone: whether the list still waits at the start, so that the
 * computers that answer close together appear together. Every place that is
 * reached is waited for: the machine that stands in, and each other computer.
 */
function useHeld(phone: boolean, hereAnswered: boolean, machines: State["machines"]): Held {
  const [, wake] = useState(0);
  const expected = phone
    ? [
        { id: "", answered: hereAnswered },
        ...Object.values(machines)
          .filter((machine) => machine.ready || lineUp(machine))
          .map((machine) => ({ id: machine.id, answered: machine.ready })),
      ]
    : [];
  const held = phone ? listStart.see(expected, Date.now()) : NOT_HELD;
  const wakeAt = held.wakeAt;
  // The wait ends by itself: the list is looked at again then.
  useEffect(() => {
    if (wakeAt === null) return;
    const timer = setTimeout(() => wake((times) => times + 1), Math.max(0, wakeAt - Date.now()));
    return () => clearTimeout(timer);
  }, [wakeAt]);
  return held;
}

/** On a phone: one small line at the top of the list, saying whether it is connected and whether it is up to date. */
function ListLine({ held, narrow }: { held: boolean; narrow: boolean }) {
  const trying = useStore(phoneTrying);
  const none = useStore(noneOn);
  const ready = useStore((state) => state.phase === "ready");
  const asking = useStore((state) => Object.keys(state.catchingUp).length > 0);
  const line = listLine({ trying, noneOn: none, catchingUp: !ready || asking || held, bannerBeside: !narrow });
  if (line === null) return null;
  return (
    <p className="list-state" role="status">
      <span className="list-state-mark" aria-hidden="true">
        {line.mark === "busy" ? <Spinner size={11} /> : <span className={`dot ${line.mark === "ok" ? "dot-ok" : "dot-away"}`} />}
      </span>
      <span className="list-state-text">{line.text}</span>
    </p>
  );
}

// ───────────────────────── the list ─────────────────────────

/**
 * `away`: in the phone layout, something lies over the list (it stays as it
 * was, scrolled where it was). `hidden`: the person hid the list (`Ctrl+B`);
 * it keeps its search and its folded headings for when it shows again.
 */
export function Sidebar({ away = false, hidden = false }: { away?: boolean; hidden?: boolean }) {
  const threads = useStore((state) => state.threads);
  const home = useStore((state) => state.info?.home ?? null);
  const version = useStore((state) => state.info?.version ?? null);
  const inSettings = useStore((state) => state.view === "settings");
  const settingsTab = useStore((state) => state.settingsTab);
  const inAutomations = useStore((state) => state.view === "automations");
  const inProjects = useStore((state) => state.view === "projects");
  const usageCard = useUsageCheck();
  const marked = useStore((state) => state.unread);
  // (What each thread's computer can do: a thread that waits to carry on by itself is not one to look at.)
  const ownCapabilities = useStore((state) => state.capabilities);
  const everyMachine = useStore((state) => state.machines);
  const everyHome = useStore((state) => state.home);
  /** The threads nobody has looked at since something happened in them, newest first. */
  const waiting = useMemo(() => {
    // (As `can` decides it: the engine of the computer the thread is on.)
    const capable = (thread: string) => {
      const machine = everyHome[thread];
      return machine !== undefined
        ? everyMachine[machine]?.capabilities.includes(CARRY_ON) === true
        : ownCapabilities?.includes(CARRY_ON) === true;
    };
    return notWaiting(toLookAt(threads, marked), capable).sort(
      (a, b) => Date.parse(b.meta.updated_at) - Date.parse(a.meta.updated_at),
    );
  }, [threads, marked, ownCapabilities, everyMachine, everyHome]);
  /** Only those are listed. */
  const [onlyWaiting, setOnlyWaiting] = useState(false);
  // Nothing left to look at: back to every thread.
  useEffect(() => {
    if (waiting.length === 0) setOnlyWaiting(false);
  }, [waiting.length]);
  // (On a phone the update is offered in its banner, not in Settings.)
  const updateReady = useStore((state) => state.update.available !== null) && atTheComputer();
  const selected = useStore((state) => state.selected);
  // ── the user's other computers (none of this shows without a Connect that has one) ──
  const connect = useStore((state) => state.connect);
  const machines = useStore((state) => state.machines);
  const homes = useStore((state) => state.home);
  const filter = useStore(machineFilterNow);
  const standIn = useStore(standInName);
  const choices = useMemo(() => filterChoices(connect, machines, standIn), [connect, machines, standIn]);
  /** The computers a thread can be started on from here. */
  const startable = useMemo(() => new Set(runChoices(connect, machines).map((machine) => machine.id)), [connect, machines]);
  /** One quiet line for each computer whose threads this window never received. */
  const awaited = Object.values(machines).filter(
    (machine) => !machine.ready && (filter === ALL || filter === machine.id),
  );
  const arrange = useSyncExternalStore(listArrange.subscribe, listArrange.get, listArrange.get);
  const chooseArrange = (next: Arrange) => {
    chooseListArrange(next);
  };
  const showArchived = useStore((state) => state.showArchived);
  const setShowArchived = (next: boolean) => {
    chooseShowArchived(next);
  };
  const archivedKept = useStore((state) => state.archivedThreads);
  useEffect(() => {
    if (!showArchived) return;
    const targets: (string | null)[] = [];
    if (filter === ALL || filter === HERE) targets.push(null);
    for (const machine of Object.values(machines)) {
      if ((filter === ALL || filter === machine.id) && lineUp(machine)) targets.push(machine.id);
    }
    for (const target of targets) void loadArchived(target);
  }, [showArchived, filter, machines]);
  const { latest, pinned, groups, archived, archivedMachine } = useMemo(() => {
    const shown = threadsShown(threads, homes, filter);
    // An archived thread opened from a search (or loaded via "Show archived") is listed in "Archived" at the foot.
    const live = Object.fromEntries(Object.entries(shown).filter(([, thread]) => !thread.meta.archived));
    const put: Record<string, ThreadSnapshot> = Object.fromEntries(
      Object.entries(shown).filter(([, thread]) => thread.meta.archived),
    );
    const archivedMachine: Record<string, string | null> = {};
    for (const id of Object.keys(put)) archivedMachine[id] = homes[id] ?? null;
    if (showArchived) {
      const keys: (string | null)[] = [];
      if (filter === ALL || filter === HERE) keys.push(null);
      for (const id of Object.keys(machines)) {
        if (filter === ALL || filter === id) keys.push(id);
      }
      for (const machine of keys) {
        const list = archivedKept[machine ?? ""] ?? [];
        for (const thread of list) {
          if (thread.meta.parent !== null || (thread.meta.side_of ?? null) !== null) continue;
          if (!(thread.meta.id in put)) {
            put[thread.meta.id] = thread;
            archivedMachine[thread.meta.id] = machine;
          }
        }
      }
    }
    return { latest: latestFirst(live), ...groupThreads(live), archived: latestFirst(put), archivedMachine };
  }, [threads, homes, filter, showArchived, archivedKept, machines]);
  /** The pinned projects of every computer: their groups come first. */
  const pins = useStore(pinnedKeys);
  const orderedGroups = useMemo(() => {
    const pinned = new Set(pins === "" ? [] : pins.split("\t"));
    const placed = groups.map((group) => ({
      group,
      project: group.project,
      noProject: group.noProject,
      /** The computer the folder is on; `null`: this one. */
      where: groupMachine(
        group.rows.map((row) => row.thread.meta.id),
        homes,
      ),
    }));
    return pinnedGroupsFirst(placed, (entry) => pinned.has(pinKey(entry.where, entry.project)));
  }, [groups, homes, pins]);
  const [collapsed, setCollapsedState] = useState<Record<string, boolean>>(() => {
    const raw = remembered("octet.collapsedProjects");
    if (raw === null || raw === "") return {};
    try {
      const parsed: unknown = JSON.parse(raw);
      if (typeof parsed === "object" && parsed !== null && !Array.isArray(parsed)) {
        const out: Record<string, boolean> = {};
        for (const [k, v] of Object.entries(parsed as Record<string, unknown>)) {
          if (typeof v === "boolean") out[k] = v;
        }
        return out;
      }
    } catch {
      // Ignore malformed JSON.
    }
    return {};
  });
  const setCollapsed = (next: Record<string, boolean>) => {
    setCollapsedState(next);
    remember("octet.collapsedProjects", JSON.stringify(next));
  };
  /** The archived ones are folded away until opened; `null`: as the person has not said, open while one is on screen. */
  const [archivedOpen, setArchivedOpen] = useState<boolean | null>(null);
  const archivedShown = archivedOpen ?? archived.some((row) => row.thread.meta.id === selected);
  const [importing, setImporting] = useState(false);
  const say = useSay();
  const narrow = useNarrow();
  const projectsOffered = useStore((state) => showsProjects(state, null)) && atTheComputer() && !narrow;
  const hints = useKeyHints();
  const ownFrame = useWindowFrame().own;
  // On a phone, the computers that answer close together at the start are listed together.
  const phone = onPhone();
  const hereAnswered = useStore((state) => state.phase === "ready");
  const held = useHeld(phone, hereAnswered, machines);
  // The "5m" on each card moves on by itself.
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 30_000);
    return () => clearInterval(timer);
  }, []);

  // ── search ──
  const [query, setQuery] = useState("");
  const alsoArchived = useStore((state) => state.searchArchived);
  const setAlsoArchived = (next: boolean) => {
    chooseSearchArchived(next);
  };
  /** What was found for `found.query` so far; `null` until something has answered. */
  const [found, setFound] = useState<{ query: string; found: Found } | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [active, setActive] = useState(0);
  const [searchFocused, setSearchFocused] = useState(false);
  const [recent, setRecent] = useState<string[]>(() => readRecentSearches());
  const field = useRef<HTMLInputElement>(null);
  const wanted = query.trim();
  const searching = wanted.length >= SEARCH_MIN;

  useEffect(() => {
    setProblem(null);
    setActive(0);
    if (!searching) {
      setFound(null);
      return;
    }
    let current = true;
    // Not on every key: once the typing pauses.
    const timer = setTimeout(() => {
      // Each computer's hits show as it answers: a slow one holds up nobody.
      searchEverywhere(wanted, alsoArchived, (now) => current && setFound({ query: wanted, found: now })).then(
        (all) => {
          if (!current) return;
          setFound({ query: wanted, found: all });
          setRecent(addRecentSearch(wanted));
        },
        (err: unknown) => current && setProblem(err instanceof Error ? err.message : String(err)),
      );
    }, 200);
    return () => {
      current = false;
      clearTimeout(timer);
    };
    // The list's choice of computer narrows what is searched.
  }, [wanted, alsoArchived, searching, filter]);

  const fresh = found !== null && found.query === wanted ? found.found : null;
  const hits = fresh?.hits ?? null;
  // While the next answer is on its way the last one stays, so the list does not flicker.
  const shown = fresh ?? found?.found ?? null;
  const shownHits = shown?.hits ?? null;

  const leave = () => {
    setQuery("");
    setFound(null);
  };
  const open = (hit: FoundHit) => {
    openHit(hit);
    leave();
  };
  const onKey = (event: KeyboardEvent<HTMLInputElement>) => {
    if (isImeEvent(event)) return;
    const count = shownHits?.length ?? 0;
    if (event.key === "Escape") {
      // Escape leaves the search, not the screen behind it.
      event.preventDefault();
      if (query === "") field.current?.blur();
      leave();
    } else if (event.key === "ArrowDown" && count > 0) {
      event.preventDefault();
      setActive((active + 1) % count);
    } else if (event.key === "ArrowUp" && count > 0) {
      event.preventDefault();
      setActive((active - 1 + count) % count);
    } else if (event.key === "Enter") {
      event.preventDefault();
      if (wanted.length >= SEARCH_MIN) setRecent(addRecentSearch(wanted));
      // Only what belongs to the words in the field is opened.
      const hit = hits?.[Math.min(active, hits.length - 1)];
      if (hit) open(hit);
    }
  };

  const nothing = latest.length === 0 && archived.length === 0 && awaited.length === 0;
  const classes = ["sidebar", away ? "screen-away" : "", hidden ? "sidebar-hidden" : ""].filter(Boolean).join(" ");
  return (
    <nav className={classes} aria-label="Threads" inert={away || hidden}>
      <div className="sidebar-top">
        {/* The top bar drags the window, where it has no title bar of Windows' own. */}
        <div className="brand" {...dragRegion(ownFrame)}>
          {!narrow && (
            <IconButton
              icon="sidebar"
              size={16}
              label={`Hide the list of threads${hints ? " (Ctrl+B)" : ""}`}
              className="list-hide"
              onClick={() => hideList(true)}
            />
          )}
          <Logo size={18} />
          <span className="brand-name">Octet</span>
          {waiting.length > 0 && !held.holding && (
            <button
              type="button"
              className={`look-badge ${onlyWaiting ? "look-badge-on" : ""}`}
              aria-pressed={onlyWaiting}
              title={
                onlyWaiting
                  ? "Show all threads again"
                  : "Show only the threads to look at (finished or needing you, not opened since)"
              }
              onClick={() => {
                setOnlyWaiting(!onlyWaiting);
                leave();
              }}
            >
              <span className="dot dot-unread" />
              {toLookAtWords(waiting.length)}
            </button>
          )}
        </div>
        <div className="search-row">
          <div className="search-field" title={hints ? "Search threads (Ctrl+Shift+F)" : undefined}>
            <Icon name="search" size={15} />
            <input
              id={SEARCH_FIELD}
              ref={field}
              type="text"
              role="searchbox"
              value={query}
              spellCheck={false}
              autoComplete="off"
              placeholder="Search"
              aria-label="Search threads"
              aria-controls="search-results"
              onChange={(event) => setQuery(event.target.value)}
              onFocus={() => {
                setRecent(readRecentSearches());
                setSearchFocused(true);
              }}
              onBlur={() => setSearchFocused(false)}
              onKeyDown={onKey}
            />
            {query !== "" && (
              <IconButton
                icon="x"
                size={13}
                label="Clear the search"
                className="search-clear"
                onClick={() => {
                  leave();
                  field.current?.focus();
                }}
              />
            )}
          </div>
          <ShowMenu
            choices={choices}
            filter={filter}
            arrange={arrange}
            onArrange={chooseArrange}
            showArchived={showArchived}
            onShowArchived={(next) => {
              setShowArchived(next);
              if (next) setArchivedOpen(true);
            }}
            onBringIn={atTheComputer() ? () => setImporting(true) : null}
          />
          {arrange === "project" && orderedGroups.length > 1 && (() => {
            const allCollapsed = orderedGroups.every(({ group }) => collapsed[group.project] === true);
            const toggleAll = () => {
              const next: Record<string, boolean> = { ...collapsed };
              for (const { group } of orderedGroups) next[group.project] = !allCollapsed;
              setCollapsed(next);
            };
            return (
              <IconButton
                icon={allCollapsed ? "down" : "up"}
                size={14}
                label={allCollapsed ? "Expand all projects" : "Collapse all projects"}
                className="list-tool"
                onClick={toggleAll}
              />
            );
          })()}
          <NewInFolder />
          <IconButton
            icon="compose"
            size={15}
            label={`New thread${hints ? " (Ctrl+N)" : ""}`}
            className="list-tool"
            onClick={() => newThread()}
          />
        </div>
        {searchFocused && query === "" && recent.length > 0 && (
          <div className="recent-searches" aria-label="Recent searches">
            <div className="recent-searches-head">
              <span>Recent searches</span>
              <button
                type="button"
                className="link recent-searches-clear"
                onMouseDown={(event) => event.preventDefault()}
                onClick={() => {
                  clearRecentSearches();
                  setRecent([]);
                }}
              >
                Clear
              </button>
            </div>
            <ul className="recent-searches-list">
              {recent.map((entry) => (
                <li key={entry} className="recent-search-item">
                  <button
                    type="button"
                    className="recent-search-pick"
                    onMouseDown={(event) => event.preventDefault()}
                    onClick={() => {
                      setQuery(entry);
                      field.current?.focus();
                    }}
                  >
                    <Icon name="history" size={12} />
                    <span className="recent-search-text">{entry}</span>
                  </button>
                  <button
                    type="button"
                    className="recent-search-remove"
                    aria-label={`Remove ${entry}`}
                    onMouseDown={(event) => event.preventDefault()}
                    onClick={() => setRecent(removeRecentSearch(entry))}
                  >
                    <Icon name="x" size={11} />
                  </button>
                </li>
              ))}
            </ul>
          </div>
        )}
      </div>
      {phone && <ListLine held={held.holding} narrow={narrow} />}
      {/* In the phone layout the list has the screen to itself: a newer Octet is offered here too. */}
      {phone && narrow && <PhoneUpdate />}

      {query !== "" ? (
        <div className="thread-list" aria-live="polite">
          <label className="check search-archived">
            <input type="checkbox" checked={alsoArchived} onChange={(event) => setAlsoArchived(event.target.checked)} />
            <Icon name="archive" size={13} />
            Also archived
          </label>
          {searching ? (
            <Results query={wanted} found={shown} problem={problem} active={active} now={now} onOpen={open} />
          ) : (
            <p className="sidebar-empty">Type at least {SEARCH_MIN} characters.</p>
          )}
        </div>
      ) : onlyWaiting && waiting.length > 0 ? (
        <div className="thread-list">
          <section className="project" aria-label="To look at">
            <header className="project-head list-head">
              <span className="list-head-name">To look at</span>
              <button type="button" className="link look-all" onClick={() => setOnlyWaiting(false)}>
                Show all
              </button>
            </header>
            <Cards rows={waiting.map((thread) => ({ thread, depth: 0 }))} now={now} withProject />
          </section>
        </div>
      ) : held.holding ? (
        <div className="thread-list">
          <p className="sidebar-empty machine-awaited">
            <Spinner size={11} /> {GETTING_THREADS}
          </p>
        </div>
      ) : (
        <div className="thread-list">
          <NeedsYouPanel />
          {nothing && (
            <div className="sidebar-empty">
              <p>
                {filter === ALL
                  ? "No threads yet"
                  : filter === HERE
                    ? say("No threads on this PC yet.")
                    : `No threads on ${machines[filter]?.name ?? "that computer"} yet.`}
              </p>
              {!showArchived && (
                <button
                  type="button"
                  className="link sidebar-empty-archived"
                  onClick={() => {
                    setShowArchived(true);
                    setArchivedOpen(true);
                  }}
                >
                  Show archived threads
                </button>
              )}
            </div>
          )}
          {awaited.map((machine) => {
            const line = awayInList(machine);
            return line !== null ? (
              <p key={machine.id} className="sidebar-empty machine-awaited">
                {line}
              </p>
            ) : filter === machine.id ? (
              <p key={machine.id} className="sidebar-empty machine-awaited">
                <Spinner size={11} /> Getting the threads of {machine.name}…
              </p>
            ) : null;
          })}
          {arrange === "latest" ? (
            <div className="cards">
              <Cards rows={latest} now={now} withProject />
            </div>
          ) : (
            <>
              {pinned.length > 0 && (
                <section className="project" aria-label="Pinned">
                  <header className="project-head list-head">
                    <span className="list-head-name">
                      <Icon name="pin" size={12} />
                      Pinned
                    </span>
                  </header>
                  <div className="cards">
                    <Cards rows={pinned} now={now} withProject />
                  </div>
                </section>
              )}
              {orderedGroups.map(({ group, where }) => {
                const closed = collapsed[group.project] === true;
                const none = group.noProject === true;
                /** A thread can be started in it from here (on another computer only while that can be done). */
                const starts = where === null || startable.has(where);
                return (
                  <section key={none ? "\u0000no-project" : group.project} className={`project ${none ? "project-none" : ""}`}>
                    <GroupHead
                      project={group.project}
                      none={none}
                      where={where}
                      starts={starts}
                      closed={closed}
                      home={home}
                      // (`~` is this computer's home folder: not for a folder of another one.)
                      homeShort={group.rows.every((row) => !(row.thread.meta.id in homes))}
                      onToggle={() => setCollapsed({ ...collapsed, [group.project]: !closed })}
                    />
                    {!closed && (
                      <div className="cards">
                        <Cards rows={group.rows} now={now} withProject={false} />
                      </div>
                    )}
                  </section>
                );
              })}
            </>
          )}
          {(archived.length > 0 || showArchived) && (
            <section className="project list-archived" aria-label="Archived">
              <header className="project-head">
                <button
                  type="button"
                  className="project-name archived-head"
                  aria-expanded={archivedShown}
                  onClick={() => setArchivedOpen(!archivedShown)}
                >
                  <span className="project-label">Archived</span>
                  <span className="archived-count">{archived.length}</span>
                  <Icon name={archivedShown ? "down" : "right"} size={13} className="project-chevron" />
                </button>
              </header>
              {archivedShown && (
                archived.length > 0 ? (
                  <div className="cards">
                    {archived.map(({ thread, depth }) => {
                      const id = thread.meta.id;
                      const on = archivedMachine[id] ?? null;
                      return (
                        <ThreadCard
                          key={id}
                          thread={thread}
                          depth={depth}
                          now={now}
                          withProject
                          machine={on}
                          onOpen={id in threads ? undefined : () => openHit({ thread: id, machine: on })}
                        />
                      );
                    })}
                  </div>
                ) : (
                  <p className="sidebar-empty">No archived threads.</p>
                )
              )}
            </section>
          )}
        </div>
      )}

      <div className="sidebar-bottom">
        <button
          type="button"
          className={`foot-button ${inSettings && settingsTab !== "usage" ? "foot-button-on" : ""}`}
          title={updateReady ? "Settings — an update is available" : "Settings"}
          aria-label="Settings"
          aria-current={inSettings && settingsTab !== "usage" ? "page" : undefined}
          onClick={() => openSettings()}
        >
          <Icon name="settings" size={16} />
          {updateReady && <span className="dot dot-unread foot-dot" title="An update is available" />}
        </button>
        <button
          type="button"
          className={`foot-button ${inAutomations ? "foot-button-on" : ""}`}
          title="Automations"
          aria-label="Automations"
          aria-current={inAutomations ? "page" : undefined}
          onClick={openAutomations}
        >
          <Icon name="clock" size={16} />
        </button>
        {/* The projects: at the computer, in the wide layout, with an engine that keeps them. */}
        {projectsOffered && (
          <button
            type="button"
            className={`foot-button ${inProjects ? "foot-button-on" : ""}`}
            title="Projects"
            aria-label="Projects"
            aria-current={inProjects ? "page" : undefined}
            onClick={openProjects}
          >
            <Icon name="folder" size={16} />
          </button>
        )}
        {usageCard && !narrow ? (
          // The usage card over the list; on the phone layout the Usage page, as without the capability.
          <UsageCardButton />
        ) : (
          <button
            type="button"
            className={`foot-button ${inSettings && settingsTab === "usage" ? "foot-button-on" : ""}`}
            title="Usage"
            aria-label="Usage"
            aria-current={inSettings && settingsTab === "usage" ? "page" : undefined}
            onClick={() => openSettings("usage")}
          >
            <Icon name="chart" size={16} />
          </button>
        )}
        {version !== null && <span className="version">v{version}</span>}
      </div>
      {importing && <ImportDialog onClose={() => setImporting(false)} />}
    </nav>
  );
}

/**
 * Sticky "Needs you · N" panel pinned at the top of the scrolling thread list
 * whenever any non-archived thread needs approval, an answer, or a sign-in.
 */
export function NeedsYouPanel() {
  const threads = useStore((state) => state.threads);
  const home = useStore((state) => state.home);
  const machines = useStore((state) => state.machines);
  const capabilities = useStore((state) => state.capabilities);
  const accounts = useStore((state) => state.accounts);
  const transcripts = useStore((state) => state.transcripts);
  const items = useMemo(() => {
    const snapshot = { threads, home, machines, capabilities, accounts, transcripts } as State;
    const out: { id: string; title: string; reason: "Approval" | "Question" | "Signed out" }[] = [];
    for (const thread of Object.values(threads)) {
      const meta = thread.meta;
      if (meta.archived || meta.side_of != null) continue;
      const machineId = home[meta.id] ?? null;
      const machine = machineId !== null ? machines[machineId] : undefined;
      const caps = machine === undefined ? capabilities : (machine.capabilities ?? null);
      const accts = accountsOf(snapshot, machineId);
      if (asksQuestion(snapshot, meta.id, meta)) {
        out.push({ id: meta.id, title: meta.title, reason: "Question" });
      } else if (meta.status === "waiting_approval") {
        out.push({ id: meta.id, title: meta.title, reason: "Approval" });
      } else if (threadNeedsSignIn(meta, accts, caps) !== null) {
        out.push({ id: meta.id, title: meta.title, reason: "Signed out" });
      }
    }
    return out;
  }, [threads, home, machines, capabilities, accounts, transcripts]);
  const selected = useStore((state) => (state.view === "chat" ? state.selected : null));
  if (items.length === 0) return null;
  return (
    <section className="needs-you-panel" aria-label={`Needs you (${items.length})`}>
      <div className="needs-you-head">
        <span className="needs-you-dot" aria-hidden="true" />
        <span className="needs-you-title">Needs you · {items.length}</span>
      </div>
      <ul className="needs-you-list">
        {items.map((item) => (
          <li key={item.id}>
            <button
              type="button"
              className={`needs-you-item ${selected === item.id ? "needs-you-item-active" : ""}`}
              onClick={() => selectThread(item.id)}
              title={`${item.title} — ${item.reason}`}
            >
              <span className="needs-you-name">{item.title}</span>
              <span className="needs-you-badge">{item.reason}</span>
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}
