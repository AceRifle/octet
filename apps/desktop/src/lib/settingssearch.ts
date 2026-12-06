// The search of Settings: what can be found (every section, every row and
// sub-heading of the tables in `settingstexts.ts`, and the names of the
// person's own things: accounts, Model Profiles, skills, commands, agents),
// how typed words find it, and how the results are ordered. Pure: the screen
// (`components/SettingsSearch.tsx`) hands in what is offered here. The rule
// that every typed word must be found, titles first, follows T3 Code's
// `settingsSearch.ts` (MIT, see THIRD-PARTY-NOTICES.md).

import { searchWords } from "./library";
import type { SettingsTab } from "./store";
import {
  sectionTarget,
  SECTIONS,
  settingTarget,
  TABLES,
  textOf,
  thingTarget,
  type SettingText,
} from "./settingstexts";

/** One thing that can be found. */
export interface SettingsEntry {
  /** Unique among the entries. */
  key: string;
  /** The section it is in. */
  tab: SettingsTab;
  /** The element on the page that is scrolled to and marked when it is chosen. */
  target: string;
  title: string;
  /** Said, muted, under the title. */
  about: string;
  /** Further words it is found by, not shown. */
  words: string;
  kind: "section" | "heading" | "row" | "thing";
}

/** The results of one section, in the order of the sections. */
export interface SettingsGroup {
  tab: SettingsTab;
  label: string;
  hits: SettingsEntry[];
}

/** What a search finds nothing for. */
export const NOTHING_FOUND = "No settings found";

/** The person's own things, as Settings shows them (`null`: not known yet). */
export interface Things {
  accounts?: readonly { id: string; label: string; detail: string }[];
  /** The programs that are not installed on the computer Settings → Accounts shows (capability `provider_install`). */
  programs?: readonly { id: string; name: string; detail: string }[];
  profiles?: readonly { alias: string; detail: string }[];
  skills?: readonly { name: string; description: string }[] | null;
  commands?: readonly { name: string; description: string }[] | null;
  agents?: readonly { name: string; description: string }[] | null;
  /** The tool servers listed in Tool servers (the person's and the project's). */
  tools?: readonly { name: string; detail: string }[] | null;
  /** The computers of the person's Connect. */
  computers?: readonly { id: string; name: string; detail: string }[];
  /** Everything that may come into the person's Connect. */
  devices?: readonly { id: string; name: string; detail: string }[] | null;
}

export interface IndexInput {
  /** Whether a section is offered here (`tabOffered`): one that is not is not searched. */
  offered: (tab: SettingsTab) => boolean;
  /** Whether a row is drawn here (`textShown`). */
  shown: (text: SettingText) => boolean;
  atComputer: boolean;
  /** How the page says a sentence here (on a phone: of the computer that stands in). */
  say: (words: string) => string;
  things: Things;
}

/** Everything that can be found, in the order of the page. */
export function settingsIndex(input: IndexInput): SettingsEntry[] {
  const entries: SettingsEntry[] = [];
  for (const section of SECTIONS) {
    if (!input.offered(section.id)) continue;
    const tab = section.id;
    entries.push({ key: `section:${tab}`, tab, target: sectionTarget(tab), title: section.label, about: "", words: "", kind: "section" });
    for (const text of Object.values(TABLES[tab] ?? {})) {
      if (!input.shown(text)) continue;
      const { title, about } = textOf(text, input.atComputer, input.say);
      entries.push({
        key: `${tab}:${text.id}`,
        tab,
        target: settingTarget(text),
        title,
        about,
        words: text.words ?? "",
        kind: text.heading === true ? "heading" : "row",
      });
    }
    for (const thing of thingsOf(tab, input.things)) entries.push(thing);
  }
  return entries;
}

function thingsOf(tab: SettingsTab, things: Things): SettingsEntry[] {
  const thing = (kind: Parameters<typeof thingTarget>[0], name: string, title: string, about: string): SettingsEntry => ({
    key: `${kind}:${name}`,
    tab,
    target: thingTarget(kind, name),
    title,
    about,
    words: "",
    kind: "thing",
  });
  switch (tab) {
    case "accounts":
      return [
        ...(things.programs ?? []).map((program) => thing("program", program.id, program.name, program.detail)),
        ...(things.accounts ?? []).map((account) => thing("account", account.id, account.label, account.detail)),
      ];
    case "profiles":
      return (things.profiles ?? []).map((profile) => thing("profile", profile.alias, profile.alias, profile.detail));
    case "skills":
      return [
        ...(things.skills ?? []).map((skill) => thing("skill", skill.name, skill.name, skill.description)),
        ...(things.commands ?? []).map((command) => thing("command", command.name, `/${command.name}`, command.description)),
      ];
    case "agents":
      return (things.agents ?? []).map((agent) => thing("agent", agent.name, agent.name, agent.description));
    case "tools":
      return (things.tools ?? []).map((tool) => thing("tool", tool.name, tool.name, tool.detail));
    case "connect":
      return [
        ...(things.computers ?? []).map((computer) => thing("computer", computer.id, computer.name, computer.detail)),
        ...(things.devices ?? []).map((device) => thing("device", device.id, device.name, device.detail)),
      ];
    default:
      return [];
  }
}

/** Every typed word is somewhere in what the entry says (as the model picker's search). */
export function entryMatches(entry: SettingsEntry, words: readonly string[]): boolean {
  const said = `${entry.title} ${entry.about} ${entry.words}`.toLowerCase();
  return words.every((word) => said.includes(word));
}

/** How well the title alone answers: the whole query at its start, the whole query in it, every word in it, or not. */
function rank(entry: SettingsEntry, query: string, words: readonly string[]): number {
  const title = entry.title.toLowerCase();
  if (title.startsWith(query)) return 3;
  if (title.includes(query)) return 2;
  if (words.every((word) => title.includes(word))) return 1;
  return 0;
}

/**
 * What a search finds, by section in the order of the sections; in a
 * section, the entries whose title answers best first, else in the order
 * of the page. Nothing typed: nothing.
 */
export function searchSettings(query: string, entries: readonly SettingsEntry[]): SettingsGroup[] {
  const words = searchWords(query);
  if (words.length === 0) return [];
  const whole = words.join(" ");
  const found = entries
    .map((entry, index) => ({ entry, index }))
    .filter(({ entry }) => entryMatches(entry, words))
    .map(({ entry, index }) => ({ entry, index, rank: rank(entry, whole, words) }));
  const groups: SettingsGroup[] = [];
  for (const section of SECTIONS) {
    const hits = found
      .filter(({ entry }) => entry.tab === section.id)
      .sort((a, b) => b.rank - a.rank || a.index - b.index)
      .map(({ entry }) => entry);
    if (hits.length > 0) groups.push({ tab: section.id, label: section.label, hits });
  }
  return groups;
}

/** The results one after another, as the arrow keys go through them. */
export function resultsInOrder(groups: readonly SettingsGroup[]): SettingsEntry[] {
  return groups.flatMap((group) => group.hits);
}

/** Ctrl+F (⌘F) with Settings open: the search of Settings, never the window's own find. */
export function isSettingsFind(event: Pick<KeyboardEvent, "key" | "code" | "ctrlKey" | "metaKey" | "shiftKey" | "altKey">, view: string): boolean {
  return (
    view === "settings" &&
    (event.ctrlKey || event.metaKey) &&
    !event.shiftKey &&
    !event.altKey &&
    (event.code === "KeyF" || event.key.toLowerCase() === "f")
  );
}
