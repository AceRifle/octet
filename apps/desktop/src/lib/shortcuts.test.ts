import { beforeEach, describe, expect, it, vi } from "vitest";

import {
  comboFromEvent,
  findConflict,
  formatShortcut,
  getShortcut,
  hasCustomShortcuts,
  isShortcutCustomized,
  matchesAnyShortcut,
  matchesShortcut,
  resetAllShortcuts,
  resetShortcut,
  setShortcut,
  SHORTCUT_DEFS,
  SHORTCUTS_STORAGE_KEY,
  subscribeShortcuts,
  type ShortcutKeyEvent,
} from "./shortcuts";

const key = (extra: Partial<ShortcutKeyEvent> = {}): ShortcutKeyEvent => ({
  key: "a",
  ctrlKey: false,
  altKey: false,
  metaKey: false,
  shiftKey: false,
  ...extra,
});

describe("desktop keyboard shortcuts registry", () => {
  const storage = new Map<string, string>();

  beforeEach(() => {
    storage.clear();
    vi.stubGlobal("localStorage", {
      getItem: (k: string) => storage.get(k) ?? null,
      setItem: (k: string, v: string) => {
        storage.set(k, v);
      },
      removeItem: (k: string) => {
        storage.delete(k);
      },
      clear: () => {
        storage.clear();
      },
    });
    resetAllShortcuts();
  });

  it("includes all existing shortcuts plus Items 20 and 21 defaults", () => {
    const ids = SHORTCUT_DEFS.map((def) => def.id);
    expect(ids).toEqual(
      expect.arrayContaining([
        "new_thread",
        "command_palette",
        "search_threads",
        "toggle_sidebar",
        "open_settings",
        "toggle_terminal",
        "toggle_browser",
        "dictation",
        "stash_draft",
        "recent_thread_next",
        "recent_thread_prev",
        "send_and_next",
        "jump_last_message",
      ]),
    );
    expect(getShortcut("new_thread")).toBe("Mod+N");
    expect(getShortcut("toggle_sidebar")).toBe("Mod+B");
    expect(getShortcut("recent_thread_next")).toBe("Ctrl+Tab");
    expect(getShortcut("recent_thread_prev")).toBe("Ctrl+Shift+Tab");
    expect(getShortcut("send_and_next")).toBe("Mod+Shift+Enter");
    expect(getShortcut("jump_last_message")).toBe("Mod+Shift+ArrowUp");
  });

  it("persists overrides and unassignments in localStorage and notifies subscribers", () => {
    const spy = vi.fn();
    const unsub = subscribeShortcuts(spy);
    expect(hasCustomShortcuts()).toBe(false);
    expect(isShortcutCustomized("new_thread")).toBe(false);

    setShortcut("new_thread", "Alt+N");
    expect(getShortcut("new_thread")).toBe("Alt+N");
    expect(isShortcutCustomized("new_thread")).toBe(true);
    expect(hasCustomShortcuts()).toBe(true);
    expect(JSON.parse(localStorage.getItem(SHORTCUTS_STORAGE_KEY) ?? "{}")).toEqual({ new_thread: "Alt+N" });

    setShortcut("jump_last_message", null);
    expect(getShortcut("jump_last_message")).toBeNull();
    expect(matchesShortcut(key({ key: "ArrowUp", ctrlKey: true, shiftKey: true }), "jump_last_message")).toBe(false);

    resetShortcut("new_thread");
    expect(getShortcut("new_thread")).toBe("Mod+N");
    expect(isShortcutCustomized("new_thread")).toBe(false);
    expect(hasCustomShortcuts()).toBe(true);

    resetAllShortcuts();
    expect(getShortcut("jump_last_message")).toBe("Mod+Shift+ArrowUp");
    expect(hasCustomShortcuts()).toBe(false);
    expect(spy.mock.calls.length).toBeGreaterThanOrEqual(4);
    unsub();
  });

  it("detects conflicts between shortcuts and ignores unassigned ones", () => {
    expect(findConflict("new_thread", "Mod+K")).toBe("command_palette");
    expect(findConflict("command_palette", "Mod+K")).toBeNull();
    setShortcut("command_palette", null);
    expect(findConflict("new_thread", "Mod+K")).toBeNull();
    // On non-Mac, Mod+M conflicts with Ctrl+M (dictation).
    expect(findConflict("new_thread", "Mod+M", false)).toBe("dictation");
  });

  it("extracts normalized combos from key events and rejects invalid presses", () => {
    expect(comboFromEvent(key({ key: "n", ctrlKey: true }), false)).toBe("Mod+N");
    expect(comboFromEvent(key({ key: "n", metaKey: true }), true)).toBe("Mod+N");
    expect(comboFromEvent(key({ key: "Tab", ctrlKey: true }), true)).toBe("Ctrl+Tab");
    expect(comboFromEvent(key({ key: "ArrowUp", ctrlKey: true, shiftKey: true }), false)).toBe("Mod+Shift+ArrowUp");
    expect(comboFromEvent(key({ key: "F8" }), false)).toBe("F8");

    // Rejects bare printable letters, Shift+letter, modifier-only, Escape, IME, AltGraph.
    expect(comboFromEvent(key({ key: "a" }), false)).toBeNull();
    expect(comboFromEvent(key({ key: "A", shiftKey: true }), false)).toBeNull();
    expect(comboFromEvent(key({ key: "Control", ctrlKey: true }), false)).toBeNull();
    expect(comboFromEvent(key({ key: "Shift", shiftKey: true }), false)).toBeNull();
    expect(comboFromEvent(key({ key: "Escape" }), false)).toBeNull();
    expect(comboFromEvent(key({ key: "n", ctrlKey: true, isComposing: true }), false)).toBeNull();
    expect(comboFromEvent(key({ key: "Process", ctrlKey: true }), false)).toBeNull();
    expect(comboFromEvent(key({ key: "n", ctrlKey: true, altKey: true, altGraph: true }), false)).toBeNull();
  });

  it("matches shortcuts accurately including layout codes and unassigned state", () => {
    expect(matchesShortcut(key({ key: "'", ctrlKey: true }), "toggle_browser")).toBe(true);
    expect(matchesShortcut(key({ key: "ä", code: "Quote", ctrlKey: true }), "toggle_browser")).toBe(true);
    expect(matchesShortcut(key({ key: "f", code: "KeyF", ctrlKey: true, shiftKey: true }), "search_threads")).toBe(true);
    expect(matchesShortcut(key({ key: "Tab", ctrlKey: true }), "recent_thread_next")).toBe(true);
    expect(matchesShortcut(key({ key: "Tab", ctrlKey: true, shiftKey: true }), "recent_thread_prev")).toBe(true);
    expect(matchesShortcut(key({ key: "Enter", ctrlKey: true, shiftKey: true }), "send_and_next")).toBe(true);
    expect(matchesShortcut(key({ key: "ArrowUp", metaKey: true, shiftKey: true }), "jump_last_message")).toBe(true);

    expect(matchesAnyShortcut(key({ key: "n", ctrlKey: true }))).toBe(true);
    setShortcut("new_thread", null);
    expect(matchesAnyShortcut(key({ key: "n", ctrlKey: true }))).toBe(false);
    setShortcut("new_thread", "Alt+N");
    expect(matchesAnyShortcut(key({ key: "n", altKey: true }))).toBe(true);
  });

  it("formats combos for Windows/Linux, macOS, and Unassigned", () => {
    expect(formatShortcut(null, false)).toBe("Unassigned");
    expect(formatShortcut("Mod+Shift+ArrowUp", false)).toBe("Ctrl+Shift+↑");
    expect(formatShortcut("Mod+Shift+ArrowUp", true)).toBe("⌘⇧↑");
    expect(formatShortcut("Ctrl+Tab", false)).toBe("Ctrl+Tab");
    expect(formatShortcut("Ctrl+Tab", true)).toBe("⌃⇥");
    expect(formatShortcut("Mod+Shift+Enter", false)).toBe("Ctrl+Shift+Enter");
    expect(formatShortcut("Mod+Shift+Enter", true)).toBe("⌘⇧↵");
  });

  it("includes prev/next user turn and effort cycle shortcuts and allows rebinding them", () => {
    expect(getShortcut("jump_prev_turn")).toBe("Mod+Alt+ArrowUp");
    expect(getShortcut("jump_next_turn")).toBe("Mod+Alt+ArrowDown");
    expect(getShortcut("effort_down")).toBe("Mod+Shift+,");
    expect(getShortcut("effort_up")).toBe("Mod+Shift+.");

    expect(matchesShortcut(key({ key: "ArrowUp", ctrlKey: true, altKey: true }), "jump_prev_turn")).toBe(true);
    expect(matchesShortcut(key({ key: "ArrowDown", ctrlKey: true, altKey: true }), "jump_next_turn")).toBe(true);
    expect(matchesShortcut(key({ key: ",", code: "Comma", ctrlKey: true, shiftKey: true }), "effort_down")).toBe(true);
    expect(matchesShortcut(key({ key: ".", code: "Period", ctrlKey: true, shiftKey: true }), "effort_up")).toBe(true);

    setShortcut("jump_prev_turn", "Alt+P");
    expect(getShortcut("jump_prev_turn")).toBe("Alt+P");
    expect(matchesShortcut(key({ key: "p", altKey: true }), "jump_prev_turn")).toBe(true);
    resetShortcut("jump_prev_turn");
    expect(getShortcut("jump_prev_turn")).toBe("Mod+Alt+ArrowUp");
  });
});
