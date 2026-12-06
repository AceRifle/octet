// What the terminals of the app need that has nothing to do with the screen:
// the bytes a terminal printed, the names on its tabs, and its colours.

import type { TerminalInfo } from "./types";

/** The bytes in a piece of base64 (what a terminal printed arrives that way). */
export function bytesOf(piece: string): Uint8Array {
  let text: string;
  try {
    text = atob(piece);
  } catch {
    // Not base64: nothing that can be shown.
    return new Uint8Array(0);
  }
  const bytes = new Uint8Array(text.length);
  for (let at = 0; at < text.length; at++) bytes[at] = text.charCodeAt(at);
  return bytes;
}

/**
 * What stands on each terminal's tab: the name of its shell, with a number
 * from the second one of the same shell on ("PowerShell", "PowerShell 2").
 */
export function tabNames(list: readonly Pick<TerminalInfo, "shell">[]): string[] {
  const seen = new Map<string, number>();
  return list.map((terminal) => {
    const name = terminal.shell.trim() === "" ? "Terminal" : terminal.shell.trim();
    const count = (seen.get(name) ?? 0) + 1;
    seen.set(name, count);
    return count === 1 ? name : `${name} ${count}`;
  });
}

/** A list of terminals, by the thread they belong to. */
export function terminalsByThread(list: readonly TerminalInfo[]): Record<string, TerminalInfo[]> {
  const by: Record<string, TerminalInfo[]> = {};
  for (const terminal of list) (by[terminal.thread] ??= []).push(terminal);
  return by;
}

/**
 * Whether a piece with this number still has to be written, when the last
 * one written had the number `last`. A piece without a number (0) comes
 * from an engine that does not count them, and is always written.
 */
export function isNewPiece(seq: number | undefined, last: number): boolean {
  return seq === undefined || seq === 0 || seq > last;
}

/** How tall the terminals may be made in a thread that is `available` pixels tall. */
export function clampHeight(wanted: number, available: number): number {
  const most = Math.max(140, Math.floor(available * 0.75));
  return Math.round(Math.min(Math.max(wanted, 140), most));
}

/**
 * What was typed into a terminal's hidden text box, from its text before a
 * key and after it: the new letters, a deleted one (DEL), or the whole text
 * when it changed without changing length. The same reading as xterm's own.
 */
export function typedBetween(before: string, after: string): string {
  if (after.length > before.length) return after.replace(before, "");
  if (after.length < before.length) return "\x7f";
  return after === before ? "" : after;
}

/**
 * On a phone, the keys for letters and digits reach a terminal as a keydown
 * that names no key (key code 229: the phone's keyboard program has it)
 * and then an `input` event that adds the letter to the terminal's hidden
 * text box. xterm reads such a key by comparing that text box a moment
 * after the keydown (`setTimeout(0)`). Keys that come faster than that
 * moment, as from a keyboard plugged into the phone or `adb shell input
 * keyevent`, are then each read against the text after all of them, and
 * written several times ("echo" became "echochohoo").
 *
 * `PhoneKeys` reads such a key at its own `input` event instead. Where it
 * takes a key (`keydown` gives false), xterm must be told not to handle that
 * keydown; everything else (Enter, Backspace, arrows, composing a word,
 * pasting) stays with xterm as it was.
 */
export class PhoneKeys {
  private before: string | null = null;
  /** A word is being composed, or xterm is still sending one that was. */
  private composing = false;

  /** A keydown, with the text box's text at that moment. False: this class takes the key, xterm must leave it. */
  keydown(event: Pick<KeyboardEvent, "keyCode" | "isComposing">, text: string): boolean {
    this.before = null;
    if (event.keyCode !== 229 || event.isComposing || this.composing) return true;
    this.before = text;
    return false;
  }

  /** An `input` event, with the text box's text after it: what was typed by a key this class took, or null. */
  input(text: string): string | null {
    if (this.before === null) return null;
    const typed = typedBetween(this.before, text);
    this.before = null;
    return typed === "" ? null : typed;
  }

  /** A keyup: whatever comes after it is not from the key that was taken. */
  keyup(): void {
    this.before = null;
  }

  compositionStart(): void {
    this.composing = true;
    this.before = null;
  }

  /** After a composition ended, once xterm has sent the composed word (after its own `setTimeout(0)`). */
  sent(): void {
    this.composing = false;
  }
}

/** The sixteen colours programs print in, for a dark and for a light screen. */
export const COLOURS = {
  dark: {
    black: "#1a1e22",
    red: "#f87171",
    green: "#4ade80",
    yellow: "#facc15",
    blue: "#60a5fa",
    magenta: "#c084fc",
    cyan: "#5eead4",
    white: "#d4d8dc",
    brightBlack: "#6b7480",
    brightRed: "#fca5a5",
    brightGreen: "#86efac",
    brightYellow: "#fde047",
    brightBlue: "#93c5fd",
    brightMagenta: "#d8b4fe",
    brightCyan: "#99f6e4",
    brightWhite: "#ffffff",
  },
  light: {
    black: "#1c1f22",
    red: "#c81e1e",
    green: "#15803d",
    yellow: "#8a6d00",
    blue: "#1d4ed8",
    magenta: "#9333ea",
    cyan: "#0f766e",
    white: "#5b646e",
    brightBlack: "#6b7480",
    brightRed: "#dc2626",
    brightGreen: "#16a34a",
    brightYellow: "#a16207",
    brightBlue: "#2563eb",
    brightMagenta: "#a855f7",
    brightCyan: "#0d9488",
    brightWhite: "#3f464d",
  },
} as const;
