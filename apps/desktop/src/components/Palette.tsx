// The command palette (Ctrl+K): every thread, of every computer, and the
// actions the page already offers in its menus and Settings, found by typing.
// Arrows move, Enter runs, Escape closes. A device that may only look is not
// offered anything that changes a thread. In the phone layout it is a sheet
// as wide as the screen.

import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from "react";

import { browserButton } from "../lib/browser";
import { CLEAR_CHOICE } from "../lib/commands";
import { isImeEvent } from "../lib/ime";
import { offeredFor, readsCopy } from "../lib/machines";
import { isNarrow, useKeyHints } from "../lib/narrow";
import { hasNoProject, NO_PROJECT } from "../lib/noproject";
import { moveIn, paletteList, threadOrder, type PaletteEntry } from "../lib/palette";
import { atTheComputer } from "../lib/phone";
import { PROJECT_PAGES } from "../lib/projectpages";
import { hideList, listHidden } from "../lib/threadlist";
import { shortcutHint, useShortcutsVersion } from "../lib/shortcuts";
import {
  archiveThread,
  unarchiveThread,
  askToClear,
  browserOf,
  can,
  canBrowse,
  canIn,
  CLEAR,
  compactThread,
  forkThread,
  getState as storeNow,
  hereName,
  interrupt,
  machineOf,
  markNotLookedAt,
  newThread,
  openAutomations,
  openProject,
  openProjects,
  openSettings,
  projectGone,
  projectNameOf,
  showsProjects,
  pinThread,
  queueHeld,
  resumeQueue,
  selectThread,
  setReviewing,
  showBrowser,
  showPalette,
  showTerminals,
  useStore,
  type State,
} from "../lib/store";
import { SEARCH_FIELD } from "./Sidebar";
import { tabOffered, TABS } from "./SettingsView";
import { Icon, IconButton } from "./ui";

/** How many of the recent projects get a "New thread in …" of their own. */
const PROJECTS_LISTED = 5;

/** Put the keyboard in the search of the thread list (Ctrl+Shift+F). */
export function focusSearch(): void {
  // A hidden list shows again first: its search is in it.
  if (listHidden.get() && !isNarrow()) {
    hideList(false);
    requestAnimationFrame(focusSearch);
    return;
  }
  const field = document.getElementById(SEARCH_FIELD);
  if (field instanceof HTMLInputElement) {
    field.focus();
    field.select();
  }
}

/** Every thread that is not archived, of every computer, those opened here last first. */
export function threadEntries(from: State): PaletteEntry[] {
  const listed = Object.values(from.threads)
    .filter((thread) => !thread.meta.archived)
    .map((thread) => ({ thread, id: thread.meta.id, updated: thread.meta.updated_at }));
  return threadOrder(listed, from.opened).map(({ thread, id }) => {
    const home = from.home[id];
    const where = home !== undefined ? (from.machines[home]?.name ?? "") : hereName(from);
    const folder = hasNoProject(thread.meta) ? NO_PROJECT : projectNameOf(from, thread.meta.project_dir, home ?? null);
    return {
      id: `thread:${id}`,
      kind: "thread",
      title: thread.meta.title.trim() === "" ? "New thread" : thread.meta.title,
      detail: [folder, where].filter((part) => part !== "").join(" · "),
      run: () => selectThread(id),
    };
  });
}

/**
 * The actions the page offers right now, as its menus and buttons offer
 * them: for the thread on screen, only what can be done with it from here
 * (nothing that changes it on a device that may only look).
 */
export function actionEntries(from: State): PaletteEntry[] {
  const entries: PaletteEntry[] = [];
  const add = (name: string, title: string, run: () => void, extra: Pick<PaletteEntry, "detail" | "keys"> = {}) =>
    entries.push({ id: `action:${name}`, kind: "action", title, run, ...extra });

  // A phone that may only look starts nothing.
  const startsThreads = atTheComputer() || from.connect?.rights !== "look";
  const keysOf = (id: Parameters<typeof shortcutHint>[0]) => {
    const label = shortcutHint(id);
    return label !== "" ? { keys: label } : {};
  };
  if (startsThreads) {
    add("new", "New thread", () => newThread(), keysOf("new_thread"));
    // (Not in a folder that is gone.)
    for (const project of from.recentProjects.filter((dir) => !projectGone(from, dir, null)).slice(0, PROJECTS_LISTED)) {
      add(`new:${project}`, `New thread in ${projectNameOf(from, project, null)}`, () => newThread(project), { detail: project });
    }
  }

  const id = from.view === "chat" ? from.selected : null;
  const thread = id !== null ? from.threads[id] : undefined;
  if (id !== null && thread !== undefined) {
    const { meta } = thread;
    const machine = machineOf(from, id);
    const offered = offeredFor(machine, from.connect?.rights ?? null);
    const copyRead = readsCopy(machine);
    const busy = meta.status === "running" || meta.status === "waiting_approval";
    const live = !meta.archived;
    const terminalShown = from.terminalsShown[id] === true && live;
    if (!copyRead) {
      add("changes", from.reviewing ? "Hide the changes" : "Show the changes", () => {
        // In the phone layout one full screen at a time, as the button does it.
        if (!from.reviewing && isNarrow() && terminalShown) showTerminals(id, false);
        setReviewing(!from.reviewing);
      });
    }
    const terminals = from.terminals[id]?.length ?? 0;
    if (live && offered.change && (can(from, "terminals", from.home[id]) || terminals > 0)) {
      const run = () => {
        if (!terminalShown && isNarrow()) {
          setReviewing(false);
          showBrowser(false);
        }
        showTerminals(id, !terminalShown);
      };
      add("terminals", terminalShown ? "Hide the terminals" : "Show the terminals", run, keysOf("toggle_terminal"));
    }
    if (browserButton({ capable: canBrowse(from, id), tabs: browserOf(from, id).tabs.length, archived: meta.archived })) {
      add("browser", from.browsing ? "Hide the browser" : "Show the browser", () => showBrowser(!from.browsing), keysOf("toggle_browser"));
    }
    if (live && offered.change) {
      if (busy) add("stop", "Stop the AI", () => interrupt(id));
      if (queueHeld(from, id)) add("resume", "Send the held messages", () => resumeQueue(id));
      if (!busy) {
        add("compact", "Free up the AI's memory", () => void compactThread(id));
        if (canIn(from, id, CLEAR)) add("clear", CLEAR_CHOICE, () => askToClear(id));
        add("fork", "Fork this thread", () => void forkThread(id, null));
      }
      if (meta.parent === null) {
        const pinned = meta.pinned === true;
        add("pin", pinned ? "Unpin this thread" : "Pin this thread to the top", () => void pinThread(id, !pinned));
      }
    }
    if (live && !copyRead && meta.parent === null) add("unread", "Mark as not looked at", () => void markNotLookedAt(id));
    if (live && offered.change) add("archive", "Archive this thread", () => archiveThread(id));
    if (!live && offered.change) add("unarchive", "Unarchive this thread", () => unarchiveThread(id));
    if (!hasNoProject(meta) && canIn(from, id, PROJECT_PAGES)) {
      add("project-settings", "Project settings", () => openProject(meta.project_dir, from.home[id] ?? null), {
        detail: projectNameOf(from, meta.project_dir, from.home[id] ?? null),
      });
    }
  }

  add("search", "Search the threads", focusSearch, keysOf("search_threads"));
  add("automations", "Automations", openAutomations);
  // (At the computer, in the wide layout, as the list's button.)
  if (showsProjects(from, null) && atTheComputer() && !isNarrow()) add("projects", "Projects", openProjects);
  for (const tab of TABS) {
    if (tabOffered(from, tab.id)) add(`settings:${tab.id}`, `Settings: ${tab.label}`, () => openSettings(tab.id), tab.id === "general" ? keysOf("open_settings") : {});
  }
  return entries;
}

export function Palette() {
  const open = useStore((state) => state.palette);
  if (!open) return null;
  return <PaletteSheet />;
}

function PaletteSheet() {
  const shortcutsVersion = useShortcutsVersion();
  // What is listed is worked out once, when the palette opens: it does not move under the keys.
  const [threads] = useState(() => threadEntries(storeNow()));
  const actions = useMemo(() => actionEntries(storeNow()), [shortcutsVersion]);
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const shown = useMemo(() => paletteList(threads, actions, query), [threads, actions, query]);
  const list = useId();
  const field = useRef<HTMLInputElement>(null);
  const [before] = useState(() => (document.activeElement instanceof HTMLElement ? document.activeElement : null));
  /** Keys are named where there is a keyboard; elsewhere a button closes it. */
  const hints = useKeyHints();

  useEffect(() => {
    field.current?.focus();
    return () => {
      // The keyboard goes back where it was, unless what ran took it somewhere.
      setTimeout(() => {
        const nowhere = document.activeElement === null || document.activeElement === document.body;
        if (nowhere && before?.isConnected) before.focus();
      }, 0);
    };
  }, [before]);

  useEffect(() => setActive(0), [query]);
  useEffect(() => {
    document.getElementById(`${list}-${active}`)?.scrollIntoView({ block: "nearest" });
  }, [active, list]);

  const close = () => showPalette(false);
  const choose = (entry: PaletteEntry | undefined) => {
    if (entry === undefined) return;
    close();
    entry.run();
  };

  const onKey = (event: KeyboardEvent<HTMLInputElement>) => {
    if (isImeEvent(event)) return;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      setActive((at) => moveIn(at, event.key === "ArrowDown" ? 1 : -1, shown.length));
    } else if (event.key === "Enter") {
      event.preventDefault();
      choose(shown[active]);
    } else if (event.key === "Escape") {
      // Escape closes the palette only, not the screen under it.
      event.preventDefault();
      event.stopPropagation();
      close();
    } else if (event.key === "Tab") {
      // The field is the only stop: the list is reached with the arrows.
      event.preventDefault();
    }
  };

  return (
    <div className="dialog-backdrop palette-backdrop" onMouseDown={(event) => event.target === event.currentTarget && close()}>
      <div className="palette" role="dialog" aria-modal="true" aria-label="Command palette">
        <div className="palette-field">
          <Icon name="search" size={15} />
          <input
            ref={field}
            className="palette-input"
            type="text"
            value={query}
            placeholder="Go to a thread, or do something…"
            role="combobox"
            aria-expanded="true"
            aria-controls={list}
            aria-autocomplete="list"
            aria-activedescendant={shown.length > 0 ? `${list}-${active}` : undefined}
            aria-label="Go to a thread, or do something"
            spellCheck={false}
            autoComplete="off"
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={onKey}
          />
          {hints ? (
            <kbd className="palette-esc">Esc</kbd>
          ) : (
            <IconButton icon="x" label="Close" className="palette-close" onClick={close} />
          )}
        </div>
        {shown.length === 0 ? (
          <p className="palette-none">Nothing matches.</p>
        ) : (
          <ul className="palette-list" id={list} role="listbox" aria-label="Threads and actions">
            {shown.map((entry, index) => (
              <li
                key={entry.id}
                id={`${list}-${index}`}
                role="option"
                aria-selected={index === active}
                className={`palette-entry ${index === active ? "palette-entry-active" : ""}`}
                onMouseMove={() => index !== active && setActive(index)}
                onMouseDown={(event) => event.preventDefault()}
                onClick={() => choose(entry)}
              >
                <Icon name={entry.kind === "thread" ? "chat" : "command"} size={14} className="palette-icon" />
                <span className="palette-title">{entry.title}</span>
                {entry.detail !== undefined && entry.detail !== "" && <span className="palette-detail">{entry.detail}</span>}
                {hints && entry.keys !== undefined && <kbd className="palette-keys">{entry.keys}</kbd>}
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}
