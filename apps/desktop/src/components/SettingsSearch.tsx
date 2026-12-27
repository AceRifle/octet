// Settings as a screen of its own: the column of its sections in the place of
// the thread list (T3 Code's settings navigation: a "Back" row, the search,
// one row per section), and the search of Settings, which is also on the
// phone layout's list of sections. What is found is `lib/settingssearch.ts`.
// (T3 Code is MIT, see THIRD-PARTY-NOTICES.md.)

import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type RefObject } from "react";

import { COMPUTER_CAP } from "../lib/computer";
import { profileSummary } from "../lib/format";
import { isImeEvent } from "../lib/ime";
import { markedParts } from "../lib/library";
import { notInstalled, searchDetail } from "../lib/providerinstall";
import { useKeyHints } from "../lib/narrow";
import { atTheComputer, dictationOffered } from "../lib/phone";
import {
  NOTHING_FOUND,
  resultsInOrder,
  searchSettings,
  settingsIndex,
  type SettingsEntry,
  type Things,
} from "../lib/settingssearch";
import { sectionLabel, sectionTarget, SECTIONS, textShown, type SettingText } from "../lib/settingstexts";
import {
  can,
  closeSettings,
  getState,
  installsOn,
  loadAgents,
  loadCommands,
  loadDevices,
  loadSkills,
  loadToolServers,
  noneOn,
  openSettings,
  projectKey,
  revealSetting,
  secretsOffered,
  settingsPages,
  useSay,
  useStore,
  type SettingsTab,
  type State,
} from "../lib/store";
import { setUpWanted } from "../lib/elsewhere";
import { deviceWords, machineWords } from "../lib/machines";
import { dragRegion, useWindowFrame } from "../lib/windowframe";
import { Icon, IconButton } from "./ui";

/** The search field of Settings (Ctrl+F puts the caret in it). */
export const SETTINGS_SEARCH = "settings-search";

/**
 * Whether a section of Settings is offered: only an engine that knows
 * dictation has a section for it; on a phone, only one that writes it down
 * for the phone (and a phone has no updates of its own here). Secrets only
 * with an engine that keeps them: this one's, or a connected computer's.
 */
export function tabOffered(state: State, id: SettingsTab): boolean {
  const canVoice = can(state, "voice") && dictationOffered(can(state, "dictation"));
  return (
    (id !== "voice" || canVoice) &&
    (id !== "updates" || atTheComputer()) &&
    (id !== "secrets" || secretsOffered(state)) &&
    (id !== "computer" || can(state, COMPUTER_CAP))
  );
}

/** Whether a section shows its settings: on a phone with none of the computers on, only Connect and Usage do. */
export function tabSearched(state: State, id: SettingsTab): boolean {
  return tabOffered(state, id) && (!noneOn(state) || id === "connect" || id === "usage");
}

/** The folder the thread on screen works for, else the next new thread's. A thread's own empty folder (no project) is not a project. */
export function projectOnScreen(state: State): string | null {
  if (state.selected === null || state.selected in state.home) return state.draft.project;
  const meta = state.threads[state.selected]?.meta;
  return meta === undefined || meta.no_project === true ? null : meta.project_dir;
}

/** The project whose own tool servers Tool servers lists too: the thread on screen's (a thread's own empty folder is none). */
export function toolServersProject(state: State): string | null {
  const meta = state.selected !== null ? state.threads[state.selected]?.meta : undefined;
  return meta === undefined || meta.no_project === true ? null : meta.project_dir;
}

/** Whether a row of a section's table is drawn here. */
export function rowShown(state: State, text: SettingText): boolean {
  return textShown(text, (capability) => can(state, capability), atTheComputer());
}

/** Put the caret in the search of Settings (in the phone layout, on the list of sections). */
export function focusSettingsSearch(): void {
  const state = getState();
  if (state.view !== "settings") openSettings();
  if (state.settingsPage) settingsPages();
  const put = () => {
    const field = document.getElementById(SETTINGS_SEARCH);
    if (field instanceof HTMLInputElement) {
      field.focus();
      field.select();
    }
  };
  if (document.getElementById(SETTINGS_SEARCH) !== null) put();
  else requestAnimationFrame(put);
}

/**
 * An element of a section that the search can choose: while it is the one
 * chosen it is marked (`setting-marked`) and scrolled into the middle.
 */
export function useMarked<T extends HTMLElement>(target: string): { marked: boolean; ref: RefObject<T | null> } {
  const n = useStore((state) => (state.settingsMark?.target === target ? state.settingsMark.n : null));
  const ref = useRef<T | null>(null);
  useEffect(() => {
    if (n === null) return;
    const still = typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    ref.current?.scrollIntoView?.({ block: "center", behavior: still ? "auto" : "smooth" });
  }, [n]);
  return { marked: n !== null, ref };
}

/** A section's title (its name from `SECTIONS`), where the search takes the section's own entry. */
export function SectionTitle({ tab }: { tab: SettingsTab }) {
  const { marked, ref } = useMarked<HTMLHeadingElement>(sectionTarget(tab));
  return (
    <h2 id={sectionTarget(tab)} ref={ref} className={marked ? "setting-marked" : undefined}>
      {sectionLabel(tab)}
    </h2>
  );
}

// ───────────────────────── the search ─────────────────────────

/** The person's own things, as far as Settings shows them; skills and agents are asked for once a search starts. */
function useThings(searching: boolean): Things {
  const accounts = useStore((state) => state.accounts);
  const versions = useStore((state) => state.providerVersions);
  const programs = useStore((state) => state.info?.providers);
  const installs = useStore((state) => installsOn(state, null));
  const profiles = useStore((state) => state.profiles);
  const catalog = useStore((state) => state.catalog);
  const project = useStore(projectOnScreen);
  const commands = useStore((state) => state.commands[projectKey(project)]);
  const connect = useStore((state) => state.connect);
  const tooling = useStore(toolServersProject);
  const libraryRev = useStore((state) => state.libraryRev);
  const [skills, setSkills] = useState<Things["skills"]>(null);
  const [agents, setAgents] = useState<Things["agents"]>(null);
  const [tools, setTools] = useState<Things["tools"]>(null);
  const [devices, setDevices] = useState<Things["devices"]>(null);
  const joined = connect?.joined != null;
  useEffect(() => {
    if (!searching) return;
    let current = true;
    loadToolServers(tooling).then(
      (list) => current && setTools((list ?? []).map((server) => ({ name: server.name, detail: server.summary }))),
      () => current && setTools([]),
    );
    if (joined) {
      loadDevices().then(
        (list) => current && setDevices(list.map((device) => ({ id: device.id, name: device.name, detail: deviceWords(device) }))),
        () => current && setDevices([]),
      );
    }
    void loadSkills(project).then(
      (list) => current && setSkills(list ?? []),
      () => current && setSkills([]),
    );
    loadAgents(project).then(
      (list) => current && setAgents(list),
      () => current && setAgents([]),
    );
    if (commands === undefined) void loadCommands(project);
    return () => {
      current = false;
    };
    // (Asked once per search, and again for another project or after a change.)
  }, [searching, project, tooling, joined, libraryRev]);
  return useMemo(
    () => ({
      // A program that is not installed is found by its name and by "install".
      programs: installs
        ? Object.values(versions)
            .filter((version) => notInstalled(version))
            .map((version) => ({
              id: version.provider,
              name: programs?.find((program) => program.id === version.provider)?.name ?? version.provider,
              detail: searchDetail(version),
            }))
        : [],
      accounts: accounts.map((account) => ({
        id: account.id,
        label: account.label,
        detail: account.kind === "api_key" ? "API key" : (account.identity ?? ""),
      })),
      profiles: profiles.map((profile) => ({ alias: profile.alias, detail: profileSummary(catalog, profile) })),
      skills,
      commands: (commands ?? []).filter((command) => command.kind === "command"),
      agents,
      tools,
      computers: (connect?.machines ?? []).map((machine) => ({
        id: machine.id,
        name: machine.name,
        detail: machineWords(machine, connect?.state === "stopped"),
      })),
      devices: joined ? devices : [],
    }),
    [accounts, versions, programs, installs, profiles, catalog, skills, commands, agents, tools, connect, joined, devices],
  );
}

/** Everything the search of Settings can find here: the sections offered, the rows drawn, the person's things. */
export function settingsEntries(state: State, say: (words: string) => string, things: Things): SettingsEntry[] {
  return settingsIndex({
    offered: (tab) => tabSearched(state, tab),
    shown: (text) => rowShown(state, text),
    atComputer: atTheComputer(),
    say,
    things,
  });
}

/** Choosing a result: its section opens, and the row is scrolled to and marked for a moment. */
export function chooseResult(entry: SettingsEntry): void {
  revealSetting(entry.tab, entry.target);
}

/** The search: what is typed, what it finds, the one the arrow keys are on, and choosing. */
function useSettingsSearch() {
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const searching = query.trim() !== "";
  const things = useThings(searching);
  const say = useSay();
  // What is offered and drawn here (capabilities, the computer or a phone), as the sections decide it.
  const capabilities = useStore((now) => now.capabilities);
  const machines = useStore((now) => now.machines);
  const connect = useStore((now) => now.connect);
  const groups = useMemo(
    () => (searching ? searchSettings(query, settingsEntries(getState(), say, things)) : []),
    [searching, query, capabilities, machines, connect, things, say],
  );
  const results = resultsInOrder(groups);
  const at = Math.min(active, Math.max(results.length - 1, 0));
  const clear = () => {
    setQuery("");
    setActive(0);
  };
  const choose = (entry: SettingsEntry) => {
    clear();
    chooseResult(entry);
  };
  const onKey = (event: KeyboardEvent<HTMLInputElement>) => {
    if (isImeEvent(event)) return;
    if (event.key === "Escape") {
      // Escape empties the search first; an empty one lets Escape close Settings (or go back).
      if (query !== "") {
        event.preventDefault();
        event.stopPropagation();
        clear();
      }
      return;
    }
    if (results.length === 0) return;
    if (event.key === "ArrowDown") {
      event.preventDefault();
      setActive((at + 1) % results.length);
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      setActive((at - 1 + results.length) % results.length);
    } else if (event.key === "Enter") {
      event.preventDefault();
      const entry = results[at];
      if (entry) choose(entry);
    }
  };
  return { query, setQuery: (next: string) => (setQuery(next), setActive(0)), searching, groups, results, at, setActive, choose, clear, onKey };
}

type Search = ReturnType<typeof useSettingsSearch>;

function SearchField({ search }: { search: Search }) {
  const hints = useKeyHints();
  const field = useRef<HTMLInputElement>(null);
  const activeId = search.searching && search.results[search.at] ? `settings-result-${search.results[search.at]!.key}` : undefined;
  return (
    <div
      className="search-field settings-search"
      title={hints ? "Search settings (Ctrl+F)" : undefined}
      // The whole row is the field (on a phone it is taller than the text in it).
      onMouseDown={(event) => {
        const at = event.target as Element;
        if (at !== field.current && at.closest?.("button") === null) {
          event.preventDefault();
          field.current?.focus();
        }
      }}
    >
      <Icon name="search" size={15} />
      <input
        id={SETTINGS_SEARCH}
        ref={field}
        type="text"
        value={search.query}
        spellCheck={false}
        autoComplete="off"
        placeholder="Search"
        aria-label="Search settings"
        role="combobox"
        aria-autocomplete="list"
        aria-expanded={search.searching && search.results.length > 0}
        aria-controls={search.searching && search.results.length > 0 ? "settings-results" : undefined}
        aria-activedescendant={activeId}
        onChange={(event) => search.setQuery(event.target.value)}
        onKeyDown={search.onKey}
      />
      {search.query !== "" && (
        <IconButton
          icon="x"
          size={13}
          label="Clear the search"
          className="search-clear"
          onClick={() => {
            search.clear();
            field.current?.focus();
          }}
        />
      )}
    </div>
  );
}

function Marked({ text, query }: { text: string; query: string }) {
  return (
    <>
      {markedParts(text, query).map((part, index) =>
        part.marked ? <mark key={index}>{part.text}</mark> : <span key={index}>{part.text}</span>,
      )}
    </>
  );
}

/** What the search found, by section; or that it found nothing. */
function Results({ search }: { search: Search }) {
  if (search.results.length === 0) {
    return (
      <p className="settings-none" role="status">
        {NOTHING_FOUND}
      </p>
    );
  }
  let index = -1;
  return (
    <div className="settings-results" id="settings-results" role="listbox" aria-label="Settings search results">
      {search.groups.map((group) => {
        const section = SECTIONS.find((entry) => entry.id === group.tab);
        return (
          <div className="settings-result-group" key={group.tab} role="group" aria-label={group.label}>
            <h3 className="settings-result-head">{group.label}</h3>
            {group.hits.map((hit) => {
              index += 1;
              const at = index;
              const on = at === search.at;
              return (
                <div
                  key={hit.key}
                  id={`settings-result-${hit.key}`}
                  role="option"
                  aria-selected={on}
                  className={`settings-result ${on ? "settings-result-on" : ""}`}
                  ref={on ? (row) => row?.scrollIntoView?.({ block: "nearest" }) : undefined}
                  onMouseMove={() => search.setActive(at)}
                  // (A click must not take the caret from the field first.)
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => search.choose(hit)}
                >
                  <Icon name={section?.icon ?? "settings"} size={16} />
                  <span className="settings-result-text">
                    <span className="settings-result-title">
                      <Marked text={hit.title} query={search.query} />
                    </span>
                    {hit.about !== "" && (
                      <span className="settings-result-about">
                        <Marked text={hit.about} query={search.query} />
                      </span>
                    )}
                  </span>
                </div>
              );
            })}
          </div>
        );
      })}
    </div>
  );
}

// ───────────────────────── the sections ─────────────────────────

/** One row per section offered here, the open one marked; in the phone layout each opens its page. */
function SectionRows({ narrow }: { narrow: boolean }) {
  const wanted = useStore((state) => state.settingsTab);
  const offered = useStore((state) => SECTIONS.filter((entry) => tabOffered(state, entry.id)).map((entry) => entry.id).join(" "));
  const open = offered.split(" ").includes(wanted) ? wanted : "general";
  // Another computer lacks a subscription the others have, and its card was not closed: Connect says so.
  const setUp = useStore((state) => setUpWanted(state.machines, state.setUpClosed).length > 0);
  return (
    <>
      {SECTIONS.filter((entry) => offered.split(" ").includes(entry.id)).map((entry) => {
        const on = open === entry.id && !narrow;
        return (
          <button
            key={entry.id}
            type="button"
            className={`settings-tab ${on ? "settings-tab-selected" : ""}`}
            aria-current={on ? "page" : undefined}
            onClick={() => openSettings(entry.id)}
          >
            <Icon name={entry.icon} size={16} />
            <span className="settings-tab-label">{entry.label}</span>
            {entry.id === "connect" && setUp && (
              <span className="settings-tab-dot" role="img" aria-label="Another of your computers can be set up like the others" />
            )}
            {narrow && <Icon name="right" size={16} className="settings-tab-go" />}
          </button>
        );
      })}
    </>
  );
}

/**
 * The whole window's Settings (not the phone layout): this column stands in
 * the place of the thread list, as wide, with "Back", the search and the
 * sections; the section itself is at the right (`SettingsView`).
 */
export function SettingsNav() {
  const search = useSettingsSearch();
  const hints = useKeyHints();
  const ownFrame = useWindowFrame().own;
  return (
    <nav className="sidebar settings-nav" aria-label="Settings sections">
      <div className="sidebar-top">
        <div className="brand settings-nav-head" {...dragRegion(ownFrame)}>
          <button type="button" className="settings-back" title={hints ? "Back (Esc)" : undefined} onClick={closeSettings}>
            <Icon name="left" size={16} />
            Back
          </button>
        </div>
        <div className="search-row">
          <SearchField search={search} />
        </div>
      </div>
      <div className="settings-nav-list">{search.searching ? <Results search={search} /> : <SectionRows narrow={false} />}</div>
    </nav>
  );
}

/** The phone layout's list of sections: the search at the top, the same results, else the sections. */
export function SettingsList() {
  const search = useSettingsSearch();
  return (
    <nav className="settings-tabs" aria-label="Settings sections">
      <div className="settings-list-search">
        <SearchField search={search} />
      </div>
      {search.searching ? <Results search={search} /> : <SectionRows narrow />}
    </nav>
  );
}
