// Showing a menu (lib/menu.ts describes them). In the program on a computer
// the operating system draws it (Tauri's `Menu.popup`), as T3 Code's desktop
// app does; where no program is around the page (the development page) the
// page draws its own (`components/ContextMenu.tsx`).

import type { MenuOptions } from "@tauri-apps/api/menu";

import { menuRows, nativeItems, type MenuEntry, type NativeItem } from "./menu";
import { atTheComputer } from "./phone";

export interface MenuAsk {
  entries: MenuEntry[];
  /** Where it opens, in the page's coordinates. */
  at: { x: number; y: number };
  /**
   * Asked for with the pointer where it is now (a right-click): the
   * operating system's menu opens at the pointer itself. Otherwise (a key,
   * a click on a title) it opens at `at`.
   */
  atPointer: boolean;
  /** Opened with the keyboard: the page's menu starts on its first entry. */
  byKey: boolean;
  /** An entry was chosen (never a sub-menu). */
  onChoose: (id: string) => void;
  /** The menu closed, chosen or not. */
  onClose?: () => void;
}

/** The page's own menu, while the page shows one (set by `ContextMenu`). */
let pageMenu: ((ask: MenuAsk) => void) | null = null;

/** The page's menu: what shows it. */
export function drawMenusWith(show: ((ask: MenuAsk) => void) | null): void {
  pageMenu = show;
}

/** Whether the operating system draws the menus: in the program, on a computer (a phone's app has no such menus). */
export function nativeMenus(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window && atTheComputer();
}

/**
 * A native menu is open, or on its way (from the first moment: before the
 * program has made it). Only one at a time: a second one asked for while
 * one is open (a late right-click event, say) would wait inside the first
 * one's loop for good, and the window with it (seen in the trial of F1).
 */
let nativeOpen = false;

/** Whether a menu is open now: Escape and the arrow keys are its own then. */
export function menuOpen(): boolean {
  return nativeOpen || pageMenuOpen;
}

let pageMenuOpen = false;

/** The page's menu says whether it is open. */
export function pageMenuShown(open: boolean): void {
  pageMenuOpen = open;
}

/** Show a menu; nothing when it would be empty. */
export async function showMenu(ask: MenuAsk): Promise<void> {
  if (menuRows(ask.entries).length === 0) return;
  if (nativeMenus()) {
    if (nativeOpen) {
      ask.onClose?.();
      return;
    }
    nativeOpen = true;
    try {
      await popNative(ask);
      return;
    } catch (err) {
      // (The page's own menu, then: a program that cannot show one is still usable.)
      console.warn("The program's own menu could not be shown:", err);
    } finally {
      nativeOpen = false;
    }
  }
  if (pageMenu === null) {
    ask.onClose?.();
    return;
  }
  pageMenu(ask);
}

async function popNative(ask: MenuAsk): Promise<void> {
  const { Menu } = await import("@tauri-apps/api/menu");
  type Items = NonNullable<MenuOptions["items"]>;
  const { LogicalPosition } = await import("@tauri-apps/api/dpi");
  const items = nativeItems(menuRows(ask.entries));
  const chose = (id: string) => ask.onChoose(id);
  // Each entry that can be chosen says so through its own action.
  const withActions = (list: NativeItem[]): Items =>
    list.map((item) => {
      if ("items" in item) return { ...item, items: withActions(item.items) };
      if ("id" in item) return { ...item, action: () => chose(item.id) };
      return item;
    }) as Items;
  const menu = await Menu.new({ items: withActions(items) });
  // (The menus shown before are let go first: never while this one is open.)
  await letGo();
  try {
    await menu.popup(ask.atPointer ? undefined : new LogicalPosition(ask.at.x, ask.at.y));
  } finally {
    ask.onClose?.();
    // The chosen entry's action comes on its own way, a moment later: the
    // menu is let go after it, unless another one is open by then (the next
    // one lets it go before it opens).
    shown.push(menu);
    setTimeout(() => {
      if (!nativeOpen) void letGo();
    }, 2000);
  }
}

/**
 * Menus that were shown, not let go yet. Letting one go while another is
 * open holds the window for good (the operating system's menu stops
 * answering, and the program with it: seen in the trial of F1), so it is
 * done only while none is.
 */
const shown: Array<{ close: () => Promise<void> }> = [];
let lettingGo: Promise<void> = Promise.resolve();

function letGo(): Promise<void> {
  lettingGo = lettingGo.then(async () => {
    for (let menu = shown.shift(); menu !== undefined; menu = shown.shift()) {
      await menu.close().catch(() => undefined);
    }
  });
  return lettingGo;
}
