// Which `/name` in a message Octet will really use as a skill or a command,
// so that the message box and the sent message can show it (blue, with its
// description on hover). It follows the sending rules exactly and nothing
// more: what is marked is what will be taken, and the text sent is never
// changed. Nothing here touches the screen.
//
// The rules it follows, in the order a message meets them:
// - the box sends the text trimmed (Composer.tsx, `submit`: `text.trim()`);
// - Octet's own `/compact`, `/clear` and `/remember` act in the page first
//   (Composer.tsx, `submit`, through `appCommand` in lib/commands.ts);
// - everything else goes to the engine, which writes `/name …` out for the AI
//   when the trimmed text starts with a typable name of one of the listed
//   commands or switched-on skills (crates/octet-engine/src/server.rs,
//   `Request::Send` → `written_out` in server/skills.rs → `slash`, `same` and
//   `typable` in crates/octet-routing/src/skills.rs);
// - a message steered in straight from the box is not written out
//   (crates/octet-runner/src/lib.rs, `RunnerCommand::Steer` with no queue id:
//   `prompt: None`).

import { appCommand, menuEntries, type MenuEntry } from "./commands";
import type { CommandInfo } from "./types";

/** A recognised name: `text.slice(start, end)` is `/name`. */
export interface SlashMark {
  start: number;
  end: number;
  entry: MenuEntry;
}

/** Where the message would go if it were sent now. */
export interface SlashPlace {
  /** It goes to a thread that exists (not the first message of a new one). */
  thread: boolean;
  /** The thread's AI is working. */
  busy: boolean;
  /** The thread's engine starts new conversations (`/clear`). */
  clears: boolean;
  /** It is written in a project folder (`/remember`). */
  project: boolean;
  /** It would be steered in rather than sent or queued. */
  steers: boolean;
}

/** A message already in the conversation: only the engine's rule can have used a name in it. */
export const SENT: SlashPlace = { thread: false, busy: false, clears: false, project: false, steers: false };

/** The same name, however it is written (`Code_Review`, `code-review`): the engine's `same`. */
export function sameName(a: string, b: string): boolean {
  const tidy = (name: string) => name.trim().toLowerCase().replace(/_/g, "-");
  return tidy(a) === tidy(b);
}

/** Whether a name can be typed as `/name`: the engine's `typable`. */
export function typable(name: string): boolean {
  return /^[A-Za-z0-9_-]+$/.test(name);
}

/** The words for a screen reader, and the card's first line: `Skill: /name`. */
export function kindLabel(entry: MenuEntry): string {
  return entry.kind === "skill" ? "Skill" : entry.kind === "command" ? "Your command" : "Octet";
}

/** What a screen reader is told while the caret is in the name. */
export function spoken(entry: MenuEntry): string {
  const about = entry.description.trim();
  return about === "" ? `${kindLabel(entry)}: /${entry.name}` : `${kindLabel(entry)}: /${entry.name}: ${about}`;
}

const OWN_NONE = { compact: false, remember: false, clear: false, fork: false };

interface SlashToken {
  name: string;
  start: number;
  end: number;
  atStart: boolean;
}

/**
 * Scan every `/name` mention in `text` (leading or inline), matching
 * `skills::slash_tokens` in `crates/octet-routing/src/skills.rs`.
 */
function scanSlashTokens(text: string): SlashToken[] {
  const tokens: SlashToken[] = [];
  let onlyWs = true;
  for (let i = 0; i < text.length; i++) {
    const ch = text[i]!;
    if (ch === "/" && (i === 0 || /\s/.test(text[i - 1]!))) {
      let end = i + 1;
      while (end < text.length && /[A-Za-z0-9_-]/.test(text[end]!)) end++;
      if (end > i + 1) {
        const next = text[end];
        const afterNext = text[end + 1];
        const blocked =
          next === "/" || (next === "." && afterNext !== undefined && /[A-Za-z0-9]/.test(afterNext));
        if (!blocked) {
          tokens.push({ name: text.slice(i + 1, end), start: i, end, atStart: onlyWs });
        }
      }
    }
    if (onlyWs && !/\s/.test(ch)) onlyWs = false;
  }
  return tokens;
}

/**
 * The recognised `/name` mentions of `text`, in ascending `start` order.
 * Commands (`/compact`, `/clear`, `/remember`, saved commands, `/init`) are
 * recognised only at the start of the message; switched-on skills are
 * recognised anywhere. `listed`: what the engine listed for the project;
 * missing while it is not known, and then only Octet's own commands can be
 * recognised.
 */
export function slashMarks(text: string, listed: readonly CommandInfo[] | undefined, place: SlashPlace): SlashMark[] {
  const message = text.trim();
  if (message.startsWith("/")) {
    const start = text.indexOf("/");
    // The name ends at the first space or new line (`slash` in octet-routing).
    const name = /^\/(\S*)/.exec(message)![1]!;
    const end = start + 1 + name.length;

    // Octet's own commands act first, as `submit` has it.
    const own = appCommand(message, place.thread && place.clears);
    const ownEntry = (wanted: string): SlashMark[] => {
      const entry = menuEntries([], { compact: true, remember: true, clear: true, fork: true }).find(
        (item) => item.name === wanted,
      )!;
      return [{ start, end, entry }];
    };
    if (own?.kind === "compact" && place.thread) return place.busy ? [] : ownEntry("compact");
    if (own?.kind === "clear" && place.thread) return place.busy ? [] : ownEntry("clear");
    if (own?.kind === "fork" && place.thread) return ownEntry("fork");
    if (own?.kind === "remember" && place.project) return ownEntry("remember");
  }

  // The engine's rule: listed commands at the start and switched-on skills anywhere, not when steered in.
  if (place.steers || listed === undefined) return [];
  const entries = menuEntries(listed, OWN_NONE);
  const marks: SlashMark[] = [];
  for (const token of scanSlashTokens(text)) {
    const entry = entries.find((item) => sameName(item.name, token.name));
    if (entry === undefined) continue;
    if (entry.kind === "skill" || token.atStart) {
      marks.push({ start: token.start, end: token.end, entry });
    }
  }
  return marks;
}

/** The text cut at the marks: plain parts and marked parts, in order. */
export function markedParts(text: string, marks: readonly SlashMark[]): { text: string; mark: SlashMark | null }[] {
  const parts: { text: string; mark: SlashMark | null }[] = [];
  let at = 0;
  for (const mark of marks) {
    if (mark.start > at) parts.push({ text: text.slice(at, mark.start), mark: null });
    parts.push({ text: text.slice(mark.start, mark.end), mark });
    at = mark.end;
  }
  if (at < text.length || parts.length === 0) parts.push({ text: text.slice(at), mark: null });
  return parts;
}

/** A rectangle on the screen, as `getClientRects` gives them. */
export interface Box {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

/** The rectangle of the marked name that the pointer is on, if any. */
export function boxAt(boxes: readonly Box[], x: number, y: number): Box | null {
  return boxes.find((box) => x >= box.left && x <= box.right && y >= box.top && y <= box.bottom) ?? null;
}

/** Whether the caret is in (or right after) the marked name. */
export function caretIn(marks: readonly SlashMark[], caret: number): SlashMark | null {
  return marks.find((mark) => caret > mark.start && caret <= mark.end) ?? null;
}
