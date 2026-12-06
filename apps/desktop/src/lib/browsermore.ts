// The browser pane's more (capability `browser_more`, as T3 Code's preview
// has them): stop, hard reload, zoom, find on page and a screenshot. What of
// them can be said without a screen: the zoom levels, the shortcuts, the find
// bar's counter, the screenshot's file name. (T3 Code is MIT, see
// THIRD-PARTY-NOTICES.md.)

import type { KeyLike } from "./browser";
import type { BrowserState } from "./types";

// ───────────────────────── zoom ─────────────────────────

/** The zoom levels in percent (T3 Code's, which are Chromium's); the engine takes the nearest. */
export const ZOOM_LEVELS = [25, 33, 50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300, 400, 500] as const;

/** How long the percent shows after the zoom changed (T3 Code's ZoomIndicator). */
export const ZOOM_SHOWN_MS = 1500;

/** The nearest level to `percent` (two as near: the lower), as the engine takes it. */
export function nearestZoom(percent: number): number {
  if (!Number.isFinite(percent)) return 100;
  let best: number = ZOOM_LEVELS[0];
  for (const level of ZOOM_LEVELS) {
    if (Math.abs(level - percent) < Math.abs(best - percent)) best = level;
  }
  return best;
}

/** The pages' zoom as the state says it (left out: 100). */
export function zoomOf(state: Pick<BrowserState, "zoom"> | null | undefined): number {
  const zoom = state?.zoom;
  return typeof zoom === "number" && zoom > 0 ? nearestZoom(zoom) : 100;
}

/** The next level up from `now` (`null` at the largest). */
export function zoomIn(now: number): number | null {
  return ZOOM_LEVELS.find((level) => level > nearestZoom(now)) ?? null;
}

/** The next level down from `now` (`null` at the smallest). */
export function zoomOut(now: number): number | null {
  const lower = ZOOM_LEVELS.filter((level) => level < nearestZoom(now));
  return lower.length > 0 ? lower[lower.length - 1]! : null;
}

/** The zoom as the menu and the indicator say it: `125%`. */
export function zoomWords(percent: number): string {
  return `${Math.round(percent)}%`;
}

// ───────────────────────── the shortcuts while the pane has the keyboard ─────────────────────────

export type PaneKey = "find" | "hard_reload" | "zoom_in" | "zoom_out" | "zoom_reset";

/** The shortcuts as the menu shows them (T3 Code's). */
export const FIND_KEYS = "Ctrl+F";
export const HARD_RELOAD_KEYS = "Ctrl+Shift+R";

/**
 * The pane's own shortcuts: Ctrl+F (find on page), Ctrl+Shift+R (hard
 * reload), Ctrl+plus, Ctrl+minus and Ctrl+0 (zoom); Cmd for Ctrl on a Mac.
 * Never with Alt or AltGr (they make characters on some keyboards).
 */
export function paneKey(event: KeyLike): PaneKey | null {
  if (event.altGraph === true || event.altKey) return null;
  if (!(event.ctrlKey || event.metaKey)) return null;
  const key = event.key.toLowerCase();
  const code = event.code ?? "";
  if (event.shiftKey && (key === "r" || code === "KeyR")) return "hard_reload";
  if (!event.shiftKey && (key === "f" || code === "KeyF")) return "find";
  // Plus is Shift+= on many keyboards: both, and the number pad's.
  if (key === "+" || key === "=" || code === "NumpadAdd") return "zoom_in";
  if (key === "-" || key === "_" || code === "NumpadSubtract") return "zoom_out";
  if (!event.shiftKey && (key === "0" || code === "Digit0" || code === "Numpad0")) return "zoom_reset";
  return null;
}

// ───────────────────────── find on page ─────────────────────────

/** How long typing in the find field waits before it searches (a word typed is one search). */
export const FIND_WAIT_MS = 120;
/** The most the find field holds (T3 Code's). */
export const FIND_MOST = 200;

export interface PageFound {
  matches: number;
  current: number;
}

export interface FindCount {
  /** `2/5`; `0/0` when nothing was found; empty while there is no text (or no answer yet). */
  label: string;
  /** Text was searched and nothing found (the counter is red). */
  none: boolean;
  /** Previous and next can be used. */
  steps: boolean;
}

/** The find bar's counter, as T3 Code's: `current/matches`, `0/0` for nothing found. */
export function findCount(text: string, found: PageFound | null): FindCount {
  if (text.length === 0 || found === null) return { label: "", none: false, steps: false };
  const matches = Math.max(0, Math.floor(found.matches));
  const current = matches === 0 ? 0 : Math.min(Math.max(0, Math.floor(found.current)), matches);
  return { label: `${current}/${matches}`, none: matches === 0, steps: matches > 0 };
}

// ───────────────────────── the screenshot ─────────────────────────

export const SHOT_SAVED = "Screenshot saved";
export const SHOT_TITLE = "Screenshot";
export const SHOT_FAILED = "Could not take a screenshot";

/** What a file name cannot hold on Windows (and `/` nowhere). */
const UNSAFE = /[<>:"/\\|?*\u0000-\u001f\u007f]/g;

/** The host of a page's address, made safe for a file name (`localhost-3000`); `page` when it has none. */
export function shotHost(url: string): string {
  let host = "";
  try {
    host = new URL(url).host;
  } catch {
    host = "";
  }
  const safe = host
    .replace(UNSAFE, "-")
    .replace(/\s+/g, " ")
    .replace(/^[\s.-]+|[\s.-]+$/g, "")
    .slice(0, 60)
    .replace(/[\s.-]+$/g, "");
  return safe === "" ? "page" : safe;
}

const two = (value: number) => String(value).padStart(2, "0");

/** The screenshot's file name: `<host> <yyyy-mm-dd hh.mm.ss>.png`, at this device's time. */
export function shotName(url: string, at: Date): string {
  const day = `${at.getFullYear()}-${two(at.getMonth() + 1)}-${two(at.getDate())}`;
  const time = `${two(at.getHours())}.${two(at.getMinutes())}.${two(at.getSeconds())}`;
  return `${shotHost(url)} ${day} ${time}.png`;
}

/** The file's own name from where it was saved (either kind of slash). */
export function fileNameOf(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

/** The folder a saved file is in. */
export function folderOf(path: string): string {
  const at = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
  return at > 0 ? path.slice(0, at) : path;
}

/** The dev page pretends to be a window that saves files (`octetMock.savesFiles(true)`). */
let pretendSaves = false;

export function pretendSavesFiles(on: boolean): void {
  pretendSaves = on;
}

/**
 * Whether this window can save a screenshot, so the camera shows: the
 * program on a computer (`atComputer`: not the phone app); the dev page only
 * while it pretends to be one.
 */
export function savesFiles(atComputer: boolean): boolean {
  const program = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
  return (program || pretendSaves) && atComputer;
}
