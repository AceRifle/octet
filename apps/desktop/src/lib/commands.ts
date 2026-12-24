// The `/` menu of the message box: what is in it, when it is open, and what
// choosing an entry does to the text. Nothing here touches the screen, so it
// can be tested on its own.

import type { CommandInfo } from "./types";

/** One line of the menu. */
export interface MenuEntry {
  name: string;
  description: string;
  /** A skill, one of the user's saved commands, or something that comes with Octet. */
  kind: "skill" | "command" | "octet";
}

/** The quiet word shown next to an entry. */
export const KIND_WORD: Record<MenuEntry["kind"], string> = {
  skill: "skill",
  command: "your command",
  octet: "Octet",
};

/** What the app does itself, when a message starts with one of its own names. */
export type AppCommand = { kind: "compact" } | { kind: "clear" } | { kind: "fork" } | { kind: "remember"; text: string };

/** What `/clear` says in the menu (the terminal's `/clear` says the same). */
export const CLEAR_ABOUT = "Start a new conversation here: the AI forgets what was said";

/** What `/fork` says in the menu. */
export const FORK_ABOUT = "Branch a new thread from this point in the conversation";

/** The thread menu's entry, and the question it asks first. */
export const CLEAR_CHOICE = "New conversation here…";
export const CLEAR_DETAIL = "The AI starts again; the messages and changes stay.";
export const CLEAR_TITLE = "Start a new conversation here?";
export const CLEAR_TEXT = "The AI starts again and is not told what was said above. Messages and changes stay.";
export const CLEAR_BUTTON = "New conversation";

/**
 * Everything the menu can offer: what the engine listed, then Octet's own
 * commands that apply right now. One of Octet's own replaces an engine entry
 * of the same name, because typing it does what Octet's does. `clear`: the
 * thread's engine starts new conversations (capability `clear`) and the
 * thread is idle.
 */
export function menuEntries(
  commands: readonly CommandInfo[],
  applies: { compact: boolean; remember: boolean; clear?: boolean; fork?: boolean },
): MenuEntry[] {
  const own: MenuEntry[] = [];
  if (applies.compact) {
    own.push({
      name: "compact",
      description: "Summarise the conversation so far to free up the AI's memory",
      kind: "octet",
    });
  }
  if (applies.clear === true) own.push({ name: "clear", description: CLEAR_ABOUT, kind: "octet" });
  if (applies.fork === true) own.push({ name: "fork", description: FORK_ABOUT, kind: "octet" });
  if (applies.remember) {
    own.push({
      name: "remember",
      description: "Add a note to what Octet remembers for this project, e.g. /remember we use pnpm",
      kind: "octet",
    });
  }
  const taken = new Set(own.map((entry) => entry.name));
  const listed = commands
    .filter((command) => command.name !== "" && !taken.has(command.name.toLowerCase()))
    .map((command): MenuEntry => ({
      name: command.name,
      description: command.description,
      kind: command.kind === "skill" ? "skill" : command.source === "built-in" ? "octet" : "command",
    }));
  return [...listed, ...own];
}

/** The `/` token the caret is currently on in the message box. */
export interface MenuMatch {
  /** Characters typed after `/` (empty right after `/`). */
  query: string;
  /** Index of `/` in `text`. */
  start: number;
  /** End of the token being typed (index of next whitespace, or `text.length`). */
  end: number;
  /** `true` when only whitespace (or nothing) precedes `/`: commands and skills are offered; `false` inline: skills only. */
  atStart: boolean;
}

/**
 * The `/` token the caret is currently on, or `null` when the menu is closed.
 * Opens at the start of the message or after any whitespace while the token
 * contains only typable name characters (`[A-Za-z0-9_-]*`).
 */
export function menuMatch(text: string, caret: number): MenuMatch | null {
  if (caret < 1 || caret > text.length) return null;
  let start = caret;
  while (start > 0 && !/\s/.test(text[start - 1]!)) start--;
  let end = caret;
  while (end < text.length && !/\s/.test(text[end]!)) end++;
  if (text[start] !== "/" || caret <= start) return null;
  const query = text.slice(start + 1, end);
  if (!/^[A-Za-z0-9_-]*$/.test(query)) return null;
  const atStart = /^\s*$/.test(text.slice(0, start));
  return { query, start, end, atStart };
}

/**
 * What to look for in the menu, or `null` when the menu is closed.
 */
export function menuQuery(text: string, caret: number): string | null {
  return menuMatch(text, caret)?.query ?? null;
}

/** Entries offered at the start of the message (all) versus inline (skills only). */
export function menuEntriesFor(entries: readonly MenuEntry[], atStart: boolean): MenuEntry[] {
  return atStart ? [...entries] : entries.filter((entry) => entry.kind === "skill");
}

/**
 * The entries that match what was typed: those whose name starts with it
 * first, then those that merely contain it, each group in the order given.
 */
export function matching(entries: readonly MenuEntry[], query: string): MenuEntry[] {
  const wanted = query.toLowerCase();
  if (wanted === "") return [...entries];
  const starts: MenuEntry[] = [];
  const contains: MenuEntry[] = [];
  for (const entry of entries) {
    const name = entry.name.toLowerCase();
    if (name.startsWith(wanted)) starts.push(entry);
    else if (name.includes(wanted)) contains.push(entry);
  }
  return [...starts, ...contains];
}

/** Replace the matched `/` token with `/name` (adding a trailing space unless one is already there). */
export function completeAt(
  text: string,
  match: Pick<MenuMatch, "start" | "end">,
  name: string,
): { text: string; caret: number } {
  const before = text.slice(0, match.start);
  const after = text.slice(match.end);
  if (after.startsWith(" ")) {
    const inserted = `/${name}`;
    return { text: `${before}${inserted}${after}`, caret: before.length + inserted.length + 1 };
  }
  const inserted = `/${name} `;
  return { text: `${before}${inserted}${after}`, caret: before.length + inserted.length };
}

/** The text after choosing an entry, and where the caret goes: right after `/name `. */
export function complete(name: string): { text: string; caret: number } {
  return completeAt("", { start: 0, end: 0 }, name);
}

/**
 * What Enter does while the menu is open: `true` completes the highlighted
 * entry, `false` sends the message as usual. A name typed in full is sent
 * with one Enter, unless the user moved the highlight (`moved`) to another
 * entry, which is then the one they mean.
 */
export function enterCompletes(matches: readonly MenuEntry[], query: string, active: number, moved: boolean): boolean {
  const typed = query.toLowerCase();
  if (!matches.some((entry) => entry.name.toLowerCase() === typed)) return true;
  const highlighted = matches[active];
  return moved && highlighted !== undefined && highlighted.name.toLowerCase() !== typed;
}

/** The next entry up or down, going round at the ends. */
export function step(index: number, by: 1 | -1, count: number): number {
  if (count <= 0) return 0;
  return (((index + by) % count) + count) % count;
}

/**
 * Whether a message is one of Octet's own commands rather than something for
 * the AI: `/compact`, `/remember` followed by what to remember, and `/clear`
 * alone where the thread's engine can start a new conversation (`clears`;
 * elsewhere it goes to the AI as it always did).
 */
export function appCommand(message: string, clears = false): AppCommand | null {
  const found = /^\/([^\s/]+)(?:\s+([\s\S]*))?$/.exec(message.trim());
  if (!found) return null;
  const name = found[1]!.toLowerCase();
  const rest = (found[2] ?? "").trim();
  if (name === "compact") return { kind: "compact" };
  if (name === "clear" && clears && rest === "") return { kind: "clear" };
  if (name === "fork" && rest === "") return { kind: "fork" };
  if (name === "remember") return { kind: "remember", text: rest };
  return null;
}
