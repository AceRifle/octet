// Unified customizable keyboard shortcut registry for the desktop app.
//
// Overrides are persisted in localStorage under `octet.shortcuts.v1` as
// `Record<ShortcutId, string | null>` where `null` means unassigned (disabled)
// and an omitted key uses its default binding.

import { useSyncExternalStore } from "react";

export const SHORTCUTS_STORAGE_KEY = "octet.shortcuts.v1";

export interface ShortcutDef {
  readonly id: ShortcutId;
  readonly label: string;
  readonly defaultCombo: string;
}

export type ShortcutId =
  | "new_thread"
  | "command_palette"
  | "search_threads"
  | "toggle_sidebar"
  | "open_settings"
  | "toggle_terminal"
  | "toggle_browser"
  | "dictation"
  | "stash_draft"
  | "recent_thread_next"
  | "recent_thread_prev"
  | "send_and_next"
  | "jump_last_message"
  | "jump_prev_turn"
  | "jump_next_turn"
  | "effort_down"
  | "effort_up";

export const SHORTCUT_DEFS: readonly ShortcutDef[] = [
  { id: "new_thread", label: "New thread", defaultCombo: "Mod+N" },
  { id: "command_palette", label: "Command palette", defaultCombo: "Mod+K" },
  { id: "search_threads", label: "Search threads", defaultCombo: "Mod+Shift+F" },
  { id: "toggle_sidebar", label: "Toggle sidebar", defaultCombo: "Mod+B" },
  { id: "open_settings", label: "Open Settings", defaultCombo: "Mod+," },
  { id: "toggle_terminal", label: "Toggle terminal", defaultCombo: "Mod+`" },
  { id: "toggle_browser", label: "Toggle browser pane", defaultCombo: "Mod+'" },
  { id: "dictation", label: "Dictation", defaultCombo: "Ctrl+M" },
  { id: "stash_draft", label: "Put message aside", defaultCombo: "Mod+Shift+S" },
  { id: "recent_thread_next", label: "Next recent thread", defaultCombo: "Ctrl+Tab" },
  { id: "recent_thread_prev", label: "Previous recent thread", defaultCombo: "Ctrl+Shift+Tab" },
  { id: "send_and_next", label: "Send and go to next thread", defaultCombo: "Mod+Shift+Enter" },
  { id: "jump_last_message", label: "Jump back to my last message", defaultCombo: "Mod+Shift+ArrowUp" },
  { id: "jump_prev_turn", label: "Previous user turn", defaultCombo: "Mod+Alt+ArrowUp" },
  { id: "jump_next_turn", label: "Next user turn", defaultCombo: "Mod+Alt+ArrowDown" },
  { id: "effort_down", label: "Lower reasoning effort", defaultCombo: "Mod+Shift+," },
  { id: "effort_up", label: "Raise reasoning effort", defaultCombo: "Mod+Shift+." },
] as const;

const DEFS_BY_ID: Readonly<Record<ShortcutId, ShortcutDef>> = Object.fromEntries(
  SHORTCUT_DEFS.map((def) => [def.id, def]),
) as Record<ShortcutId, ShortcutDef>;

export interface ShortcutKeyEvent {
  key: string;
  code?: string;
  ctrlKey: boolean;
  altKey: boolean;
  metaKey: boolean;
  shiftKey: boolean;
  isComposing?: boolean;
  keyCode?: number;
  altGraph?: boolean;
  getModifierState?: (key: "AltGraph") => boolean;
}

export type ShortcutOverrides = Partial<Record<ShortcutId, string | null>>;

export function isMacPlatform(): boolean {
  if (typeof navigator === "undefined") return false;
  const platform =
    (navigator as { userAgentData?: { platform?: string } }).userAgentData?.platform ?? navigator.platform ?? "";
  return /mac/i.test(platform);
}

function readStoredOverrides(): ShortcutOverrides {
  try {
    if (typeof localStorage === "undefined") return {};
    const raw = localStorage.getItem(SHORTCUTS_STORAGE_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw) as unknown;
    if (parsed === null || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    const out: ShortcutOverrides = {};
    for (const [k, v] of Object.entries(parsed as Record<string, unknown>)) {
      if (!(k in DEFS_BY_ID)) continue;
      if (v === null || (typeof v === "string" && parseCombo(v) !== null)) {
        out[k as ShortcutId] = v;
      }
    }
    return out;
  } catch {
    return {};
  }
}

function writeStoredOverrides(overrides: ShortcutOverrides): void {
  try {
    if (typeof localStorage === "undefined") return;
    if (Object.keys(overrides).length === 0) localStorage.removeItem(SHORTCUTS_STORAGE_KEY);
    else localStorage.setItem(SHORTCUTS_STORAGE_KEY, JSON.stringify(overrides));
  } catch {
    // Ignore storage errors (private mode / quota).
  }
}

let overrides: ShortcutOverrides = readStoredOverrides();
let snapshotVersion = 0;
const listeners = new Set<() => void>();
let changeHook: ((next: ShortcutOverrides) => void) | null = null;

function notify(): void {
  snapshotVersion += 1;
  for (const listener of listeners) listener();
}

function sanitizeOverrides(raw: Readonly<Record<string, string | null>> | undefined | null): ShortcutOverrides {
  if (!raw || typeof raw !== "object") return {};
  const out: ShortcutOverrides = {};
  for (const [k, v] of Object.entries(raw)) {
    if (!(k in DEFS_BY_ID)) continue;
    const id = k as ShortcutId;
    if (v === null) {
      out[id] = null;
    } else if (typeof v === "string") {
      const normalized = normalizeCombo(v);
      if (normalized !== null && normalized !== DEFS_BY_ID[id].defaultCombo) {
        out[id] = normalized;
      }
    }
  }
  return out;
}

function overridesEqual(a: ShortcutOverrides, b: ShortcutOverrides): boolean {
  const keysA = Object.keys(a) as ShortcutId[];
  const keysB = Object.keys(b) as ShortcutId[];
  if (keysA.length !== keysB.length) return false;
  return keysA.every((key) => Object.prototype.hasOwnProperty.call(b, key) && a[key] === b[key]);
}

/** Register a callback invoked whenever the user changes shortcuts locally (used to sync to the engine). */
export function setShortcutsChangeHook(hook: ((next: ShortcutOverrides) => void) | null): void {
  changeHook = hook;
}

/** Current custom shortcut overrides (`id -> combo | null`). */
export function getShortcutOverrides(): ShortcutOverrides {
  return { ...overrides };
}

/** Apply shortcuts arrived from the engine/Connect without echoing them back. */
export function applySyncedShortcuts(incoming: Readonly<Record<string, string | null>> | undefined): void {
  const next = sanitizeOverrides(incoming);
  if (overridesEqual(overrides, next)) return;
  overrides = next;
  writeStoredOverrides(overrides);
  notify();
}

/** Subscribe to shortcut changes (for `useSyncExternalStore` and listeners). */
export function subscribeShortcuts(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Monotonic version counter for React reactivity via `useSyncExternalStore`. */
export function getShortcutsVersion(): number {
  return snapshotVersion;
}

/** React hook that re-renders whenever any shortcut binding changes. */
export function useShortcutsVersion(): number {
  return useSyncExternalStore(subscribeShortcuts, getShortcutsVersion, getShortcutsVersion);
}

/** Effective shortcut combo for `id`, or `null` if unassigned. */
export function getShortcut(id: ShortcutId): string | null {
  if (Object.prototype.hasOwnProperty.call(overrides, id)) {
    return overrides[id] ?? null;
  }
  return DEFS_BY_ID[id].defaultCombo;
}

/** Whether `id` has a custom override (rebound or unassigned) differing from its default. */
export function isShortcutCustomized(id: ShortcutId): boolean {
  return Object.prototype.hasOwnProperty.call(overrides, id);
}

/** Whether any shortcut is currently customized or unassigned. */
export function hasCustomShortcuts(): boolean {
  return Object.keys(overrides).length > 0;
}

/** Assign a custom combo or `null` (unassigned) to `id`. Setting back to default clears the override. */
export function setShortcut(id: ShortcutId, combo: string | null): void {
  const normalized = combo === null ? null : normalizeCombo(combo);
  const next: ShortcutOverrides = { ...overrides };
  if (normalized === DEFS_BY_ID[id].defaultCombo) {
    delete next[id];
  } else {
    next[id] = normalized;
  }
  overrides = next;
  writeStoredOverrides(overrides);
  notify();
  changeHook?.({ ...overrides });
}

/** Reset one shortcut back to its default binding. */
export function resetShortcut(id: ShortcutId): void {
  if (!Object.prototype.hasOwnProperty.call(overrides, id)) return;
  const next: ShortcutOverrides = { ...overrides };
  delete next[id];
  overrides = next;
  writeStoredOverrides(overrides);
  notify();
  changeHook?.({ ...overrides });
}

/** Reset all shortcuts back to their defaults. */
export function resetAllShortcuts(): void {
  overrides = {};
  writeStoredOverrides(overrides);
  notify();
  changeHook?.({});
}

// ───────────────────────── parsing & matching ─────────────────────────

export interface ParsedCombo {
  mod: boolean;
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  key: string;
}

const KEY_ALIASES: Readonly<Record<string, string>> = {
  up: "ArrowUp",
  arrowup: "ArrowUp",
  down: "ArrowDown",
  arrowdown: "ArrowDown",
  left: "ArrowLeft",
  arrowleft: "ArrowLeft",
  right: "ArrowRight",
  arrowright: "ArrowRight",
  enter: "Enter",
  return: "Enter",
  tab: "Tab",
  backspace: "Backspace",
  delete: "Delete",
  del: "Delete",
  home: "Home",
  end: "End",
  pageup: "PageUp",
  pagedown: "PageDown",
  space: "Space",
  " ": "Space",
};

const MODIFIER_KEYS = new Set([
  "Control",
  "Shift",
  "Alt",
  "Meta",
  "AltGraph",
  "CapsLock",
  "NumLock",
  "ScrollLock",
  "OS",
]);

function isFunctionKey(key: string): boolean {
  return /^F([1-9]|1[0-2])$/.test(key);
}

function canonicalKeyName(raw: string): string | null {
  if (raw === "") return null;
  const lower = raw.toLowerCase();
  if (lower in KEY_ALIASES) return KEY_ALIASES[lower]!;
  if (/^f([1-9]|1[0-2])$/.test(lower)) return raw.toUpperCase();
  if (/^[a-z]$/i.test(raw)) return raw.toUpperCase();
  if (raw.length === 1) return raw;
  return null;
}

export function parseCombo(combo: string): ParsedCombo | null {
  if (combo.trim() === "") return null;
  // Split on `+`, preserving a trailing literal `+` key (e.g. `Mod++`).
  const parts: string[] = [];
  let current = "";
  for (let i = 0; i < combo.length; i++) {
    const ch = combo[i]!;
    if (ch === "+" && current !== "") {
      parts.push(current);
      current = "";
    } else {
      current += ch;
    }
  }
  if (current !== "") parts.push(current);
  if (parts.length === 0) return null;

  let mod = false;
  let ctrl = false;
  let alt = false;
  let shift = false;
  const rawKey = parts[parts.length - 1]!;
  for (let i = 0; i < parts.length - 1; i++) {
    const token = parts[i]!.toLowerCase();
    if (token === "mod" || token === "cmdorctrl" || token === "meta" || token === "cmd") mod = true;
    else if (token === "ctrl" || token === "control") ctrl = true;
    else if (token === "alt" || token === "option") alt = true;
    else if (token === "shift") shift = true;
    else return null;
  }
  const key = canonicalKeyName(rawKey);
  if (key === null) return null;
  return { mod, ctrl, alt, shift, key };
}

function serializeParsed(parsed: ParsedCombo): string {
  const tokens: string[] = [];
  if (parsed.mod) tokens.push("Mod");
  if (parsed.ctrl) tokens.push("Ctrl");
  if (parsed.alt) tokens.push("Alt");
  if (parsed.shift) tokens.push("Shift");
  tokens.push(parsed.key);
  return tokens.join("+");
}

function normalizeCombo(combo: string): string {
  const parsed = parseCombo(combo);
  return parsed !== null ? serializeParsed(parsed) : combo;
}

function conflictKey(combo: string, isMac: boolean): string {
  const parsed = parseCombo(combo);
  if (parsed === null) return combo;
  // On non-Mac, Mod and Ctrl both map to Ctrl.
  const mod = isMac ? parsed.mod : parsed.mod || parsed.ctrl;
  const ctrl = isMac ? parsed.ctrl : false;
  return serializeParsed({ mod, ctrl, alt: parsed.alt, shift: parsed.shift, key: parsed.key });
}

/** Find another shortcut currently bound to `combo`, or `null` if none conflicts. */
export function findConflict(id: ShortcutId, combo: string, isMac = isMacPlatform()): ShortcutId | null {
  const target = conflictKey(combo, isMac);
  for (const def of SHORTCUT_DEFS) {
    if (def.id === id) continue;
    const active = getShortcut(def.id);
    if (active !== null && conflictKey(active, isMac) === target) return def.id;
  }
  return null;
}

function isAltGraph(event: ShortcutKeyEvent): boolean {
  if (event.altGraph === true) return true;
  try {
    return typeof event.getModifierState === "function" && event.getModifierState("AltGraph") === true;
  } catch {
    return false;
  }
}

function isImeLike(event: ShortcutKeyEvent): boolean {
  return (
    event.isComposing === true ||
    event.keyCode === 229 ||
    event.key === "Process" ||
    event.key === "Dead" ||
    event.key === "Unidentified"
  );
}

const CODE_TO_KEY: Readonly<Record<string, string>> = {
  Quote: "'",
  Backquote: "`",
  Comma: ",",
  Period: ".",
  Slash: "/",
  Semicolon: ";",
  BracketLeft: "[",
  BracketRight: "]",
  Minus: "-",
  Equal: "=",
};

function keyFromEvent(event: ShortcutKeyEvent): string | null {
  if (event.code !== undefined) {
    if (/^Key[A-Z]$/.test(event.code)) return event.code.slice(3);
    if (/^Digit[0-9]$/.test(event.code)) return event.code.slice(5);
    if (event.code in CODE_TO_KEY) return CODE_TO_KEY[event.code]!;
  }
  return canonicalKeyName(event.key);
}

/**
 * Extract a normalized shortcut combo string from a keydown event.
 * Returns `null` for modifier-only presses, bare printable keys without a
 * command/ctrl/alt modifier, Escape, AltGraph, or IME events.
 */
export function comboFromEvent(event: ShortcutKeyEvent, isMac = isMacPlatform()): string | null {
  if (isImeLike(event) || isAltGraph(event)) return null;
  if (MODIFIER_KEYS.has(event.key) || event.key === "Escape") return null;

  const key = keyFromEvent(event);
  if (key === null) return null;

  const mod = isMac ? event.metaKey : event.ctrlKey || event.metaKey;
  const ctrl = isMac ? event.ctrlKey : false;
  const alt = event.altKey;
  const shift = event.shiftKey;

  // Bare keys (or Shift + bare key) are rejected unless they are function keys F1-F12.
  if (!mod && !ctrl && !alt && !isFunctionKey(key)) return null;

  return serializeParsed({ mod, ctrl, alt, shift, key });
}

function keyMatchesParsed(event: ShortcutKeyEvent, targetKey: string): boolean {
  if (targetKey === "Space") return event.key === " " || event.code === "Space";
  if (/^[A-Z]$/.test(targetKey)) {
    return event.key.toUpperCase() === targetKey || event.code === `Key${targetKey}`;
  }
  if (/^[0-9]$/.test(targetKey)) {
    return event.key === targetKey || event.code === `Digit${targetKey}`;
  }
  if (targetKey === "'") return event.key === "'" || event.code === "Quote";
  if (targetKey === "`") return event.key === "`" || event.code === "Backquote";
  if (targetKey === ",") return event.key === "," || event.code === "Comma";
  if (targetKey === ".") return event.key === "." || event.code === "Period";
  return event.key === targetKey || event.key.toLowerCase() === targetKey.toLowerCase();
}

export function matchesCombo(event: ShortcutKeyEvent, combo: string | null): boolean {
  if (combo === null) return false;
  if (isImeLike(event) || isAltGraph(event)) return false;
  const parsed = parseCombo(combo);
  if (parsed === null) return false;

  if (event.altKey !== parsed.alt) return false;
  if (event.shiftKey !== parsed.shift) return false;

  if (parsed.mod && parsed.ctrl) {
    if (!event.metaKey || !event.ctrlKey) return false;
  } else if (parsed.mod) {
    if (!event.ctrlKey && !event.metaKey) return false;
  } else if (parsed.ctrl) {
    if (!event.ctrlKey || event.metaKey) return false;
  } else {
    if (event.ctrlKey || event.metaKey) return false;
  }

  return keyMatchesParsed(event, parsed.key);
}

/** Whether `event` matches the active (possibly customized) binding for `id`. Always false if unassigned. */
export function matchesShortcut(event: ShortcutKeyEvent, id: ShortcutId): boolean {
  return matchesCombo(event, getShortcut(id));
}

/** Whether `event` matches any currently assigned Octet shortcut. */
export function matchesAnyShortcut(event: ShortcutKeyEvent): boolean {
  for (const def of SHORTCUT_DEFS) {
    if (matchesShortcut(event, def.id)) return true;
  }
  return false;
}

/** Whether a shortcut combo includes a held modifier key (Ctrl, Mod, or Alt). */
export function hasHeldModifier(combo: string | null): boolean {
  if (combo === null) return false;
  const parsed = parseCombo(combo);
  return parsed !== null && (parsed.mod || parsed.ctrl || parsed.alt);
}

const DISPLAY_KEY_COMMON: Readonly<Record<string, string>> = {
  ArrowUp: "↑",
  ArrowDown: "↓",
  ArrowLeft: "←",
  ArrowRight: "→",
};

const DISPLAY_KEY_MAC: Readonly<Record<string, string>> = {
  ...DISPLAY_KEY_COMMON,
  Enter: "↵",
  Tab: "⇥",
  Backspace: "⌫",
  Delete: "⌦",
};

/** Format a shortcut combo for display (e.g. `"Ctrl+Shift+↑"`, `"⌘⇧↑"`, or `"Unassigned"`). */
export function formatShortcut(combo: string | null, isMac = isMacPlatform()): string {
  if (combo === null) return "Unassigned";
  const parsed = parseCombo(combo);
  if (parsed === null) return combo;

  if (isMac) {
    const parts: string[] = [];
    if (parsed.mod) parts.push("⌘");
    if (parsed.ctrl) parts.push("⌃");
    if (parsed.alt) parts.push("⌥");
    if (parsed.shift) parts.push("⇧");
    parts.push(DISPLAY_KEY_MAC[parsed.key] ?? parsed.key);
    return parts.join("");
  }

  const parts: string[] = [];
  if (parsed.mod || parsed.ctrl) parts.push("Ctrl");
  if (parsed.alt) parts.push("Alt");
  if (parsed.shift) parts.push("Shift");
  parts.push(DISPLAY_KEY_COMMON[parsed.key] ?? parsed.key);
  return parts.join("+");
}

/** Formatted display label for a shortcut id, or `""` if unassigned (useful for hints/menus). */
export function shortcutHint(id: ShortcutId, isMac = isMacPlatform()): string {
  const combo = getShortcut(id);
  return combo === null ? "" : formatShortcut(combo, isMac);
}
