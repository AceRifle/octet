// Octet's right-click menus, without the page: what was clicked decides the
// entries (a thread's card, a project's heading, a field, a link, the
// terminal, selected text, a picture, a sent file), and anywhere else
// nothing shows. A menu is a plain description (`MenuEntry`, as T3 Code's
// `ContextMenuItem`): in the program the operating system draws it
// (`lib/showmenu.ts`), elsewhere the page does (`components/ContextMenu.tsx`).
// The web view's own menu (Back, Reload, Inspect, …) never shows. The
// browser's own keys (reload, print, save the page, …) do nothing in the
// program either.

import { isOctetShortcut, type KeyLike } from "./browser";
import { headExtras } from "./projectpages";

/** What the operating system's own edit entries do in the program (the keys Ctrl+X, C, V and A). */
export type EditEntry = "Cut" | "Copy" | "Paste" | "SelectAll";

/**
 * One entry of a menu. A native entry has no tooltip, so one that cannot be
 * chosen is disabled, and where the reason matters it says so in its own
 * words ("Fork thread (wait for the AI)").
 */
export interface MenuEntry<Id extends string = string> {
  id: Id;
  label: string;
  disabled?: boolean;
  /** A check mark: on or off. Missing: not an entry that is checked. */
  checked?: boolean;
  /** It ends something: drawn in the danger colour on the page, after a line. */
  destructive?: boolean;
  /** A line above it (only between entries). */
  separatorBefore?: boolean;
  /** A sub-menu: the entry opens it, and is not chosen itself. One with nothing in it is not shown. */
  children?: MenuEntry<Id>[];
  /** In the program, the operating system's own edit entry does it, on what has the keyboard. */
  edit?: EditEntry;
}

/** A row of a menu as it is drawn: an entry, or a line between two. */
export type MenuRow<Id extends string = string> =
  | { kind: "separator" }
  | { kind: "entry"; entry: MenuEntry<Id>; children: MenuRow<Id>[] | null };

/**
 * The rows of a menu, as T3 Code lays them out: a line where an entry asks
 * for one and before the first entry that ends something (unless a line
 * already starts its part), never two in a row, none first or last; a
 * sub-menu with nothing in it is left out.
 */
export function menuRows<Id extends string>(entries: readonly MenuEntry<Id>[]): MenuRow<Id>[] {
  const rows: MenuRow<Id>[] = [];
  let destructiveLine = false;
  let sectionByLine = false;
  const line = () => {
    if (rows.length > 0 && rows[rows.length - 1]?.kind !== "separator") rows.push({ kind: "separator" });
  };
  for (const entry of entries) {
    let children: MenuRow<Id>[] | null = null;
    if (entry.children !== undefined) {
      children = menuRows(entry.children);
      if (children.length === 0) continue;
    }
    if (entry.separatorBefore === true) {
      line();
      sectionByLine = true;
    }
    if (entry.destructive === true && !destructiveLine && !sectionByLine && rows.length > 0) {
      line();
      destructiveLine = true;
    }
    rows.push({ kind: "entry", entry, children });
  }
  while (rows.length > 0 && rows[rows.length - 1]?.kind === "separator") rows.pop();
  return rows;
}

/** The entry with this id, also inside a sub-menu. */
export function findEntry<Id extends string>(entries: readonly MenuEntry<Id>[], id: string): MenuEntry<Id> | null {
  for (const entry of entries) {
    if (entry.id === id && entry.children === undefined) return entry;
    const inside = entry.children !== undefined ? findEntry(entry.children, id) : null;
    if (inside !== null) return inside;
  }
  return null;
}

/** One item of a native menu, as Tauri's `Menu.new` takes them. */
export type NativeItem =
  | { item: "Separator" }
  | { item: EditEntry; text: string }
  | { id: string; text: string; enabled: boolean; checked?: boolean }
  | { id: string; text: string; enabled: boolean; items: NativeItem[] };

/**
 * A menu for the operating system to draw. An edit entry that can be chosen
 * is the system's own (it acts on the focused field as its keys do); a `&`
 * is doubled, or Windows takes it for the key of a shortcut.
 */
export function nativeItems(rows: readonly MenuRow[]): NativeItem[] {
  return rows.map((row): NativeItem => {
    if (row.kind === "separator") return { item: "Separator" };
    const { entry } = row;
    const text = entry.label.replaceAll("&", "&&");
    const enabled = entry.disabled !== true;
    if (row.children !== null) return { id: entry.id, text, enabled, items: nativeItems(row.children) };
    if (entry.edit !== undefined && enabled) return { item: entry.edit, text };
    return entry.checked !== undefined ? { id: entry.id, text, enabled, checked: entry.checked } : { id: entry.id, text, enabled };
  });
}

/** A field that text is typed in. */
export interface FieldFacts {
  /** Some of its text is selected. */
  selected: boolean;
  /** It can be read but not changed. */
  readOnly: boolean;
  /**
   * The text on the clipboard: `undefined` while it is being read, `null`
   * when there is none (or it cannot be read).
   */
  clipboard: string | null | undefined;
}

/** A project's heading in the list, or the project in a thread's header. */
export interface ProjectFacts {
  /** The folder; `""` for the heading of the threads without one. */
  project: string;
  /** The computer it is on; `null`: this one. */
  machine: string | null;
  /** A thread can be started there from here. */
  starts: boolean;
  /** The heading of the threads without a project. */
  noProject: boolean;
  /** Its engine keeps projects (`project_pages`): its page and removing it are offered. */
  pages?: boolean;
  /** It may be removed from here (not by a device that may only look). */
  change?: boolean;
  /** Its engine says the folder is gone: no new thread there, nor opening it. */
  missing?: boolean;
  /** Its folder can be re-pointed locally (capability `project_relocate`). */
  relocate?: boolean;
}

/** A picture: sent with a message, waiting in the message box, or shown large. */
export interface PictureFacts {
  /** The thread of its message; `null` for one not sent yet. */
  thread: string | null;
  path: string;
  name: string;
  /** Its file is on this computer, and this is a computer: it can be opened here and its path named. */
  here: boolean;
}

/** A file that went with a message, on this computer. */
export interface FileFacts {
  thread: string;
  path: string;
  name: string;
}

/** What the right-click was on, the innermost that has a menu first. */
export type MenuTarget =
  | { kind: "field"; field: FieldFacts }
  | { kind: "terminal"; selected: boolean }
  | { kind: "link"; href: string }
  | { kind: "picture"; picture: PictureFacts }
  | { kind: "selection"; text: string; inTranscript?: boolean }
  | { kind: "file"; file: FileFacts }
  | { kind: "thread"; thread: string }
  | { kind: "project"; project: ProjectFacts }
  | { kind: "none" };

/** What was found under the pointer, as the page has it (see `ContextMenu`). */
export interface Found {
  field?: FieldFacts | null;
  terminal?: { selected: boolean } | null;
  link?: string | null;
  picture?: PictureFacts | null;
  file?: FileFacts | null;
  thread?: string | null;
  project?: ProjectFacts | null;
  /** The text selected on the page, when the click was on it. */
  selection?: string | null;
  /** Whether the selection is inside a thread transcript (enables "Quote"). */
  selectionInTranscript?: boolean;
}

/**
 * Which menu it is. A field and the terminal take their own text first; a
 * link inside a row is still a link; a picture is a picture, also inside a
 * selection; selected text that was clicked is copied, also inside a row.
 */
export function targetOf(found: Found): MenuTarget {
  if (found.field) return { kind: "field", field: found.field };
  if (found.terminal) return { kind: "terminal", selected: found.terminal.selected };
  if (found.link) return { kind: "link", href: found.link };
  if (found.picture) return { kind: "picture", picture: found.picture };
  if (found.selection) {
    return {
      kind: "selection",
      text: found.selection,
      ...(found.selectionInTranscript === true ? { inTranscript: true } : {}),
    };
  }
  if (found.file) return { kind: "file", file: found.file };
  if (found.thread) return { kind: "thread", thread: found.thread };
  if (found.project) return { kind: "project", project: found.project };
  return { kind: "none" };
}

/** Cut, Copy, Paste and Select all, as the field allows them now. */
export function fieldItems(field: FieldFacts): MenuEntry[] {
  const pastes = !field.readOnly && typeof field.clipboard === "string" && field.clipboard !== "";
  return [
    { id: "cut", label: "Cut", edit: "Cut", disabled: field.readOnly || !field.selected },
    { id: "copy", label: "Copy", edit: "Copy", disabled: !field.selected },
    { id: "paste", label: "Paste", edit: "Paste", disabled: !pastes },
    { id: "select-all", label: "Select all", edit: "SelectAll" },
  ];
}

/** The terminal: Copy while something in it is selected, and Paste. */
export function terminalItems(selected: boolean): MenuEntry[] {
  return [...(selected ? [{ id: "copy", label: "Copy" }] : []), { id: "paste", label: "Paste" }];
}

export function linkItems(): MenuEntry[] {
  return [
    { id: "open-link", label: "Open link" },
    { id: "copy-link", label: "Copy link address" },
  ];
}

export function selectionItems(inTranscript = false): MenuEntry[] {
  return inTranscript
    ? [
        { id: "copy", label: "Copy" },
        { id: "quote", label: "Quote" },
      ]
    : [{ id: "copy", label: "Copy" }];
}

/**
 * A project's heading (and the project in a thread's header). `atComputer`:
 * this is a computer (a phone opens no folder). A folder of another computer
 * cannot be opened from here; the heading of the threads without a project
 * has no one folder to open or name. With an engine that keeps projects,
 * "Project settings" and "Remove project" follow (`headExtras`); a folder
 * that is gone offers neither a new thread nor opening it.
 */
export function projectItems(project: ProjectFacts, atComputer: boolean): MenuEntry[] {
  const items: MenuEntry[] = [];
  const missing = project.missing === true;
  const canRelocate = !project.noProject && project.relocate === true && project.machine === null && atComputer;
  if (missing && canRelocate) items.push({ id: "relocate-project", label: "Point to moved folder…" });
  if (project.starts && !missing) items.push({ id: "new-thread", label: "New thread" });
  if (!project.noProject) {
    items.push({ id: "copy-path", label: "Copy path" });
    if (project.machine === null && atComputer && !missing) items.push({ id: "open-folder", label: "Open folder" });
    if (!missing && canRelocate) items.push({ id: "relocate-project", label: "Point to moved folder…" });
    items.push(...headExtras(project.pages === true, project.change === true));
  }
  return items;
}

/**
 * A picture, as T3 Code's media menu has it: its path and its file viewer
 * when the file is on this computer, then saving and copying the picture
 * itself. `copies`: a picture can be put on the clipboard here.
 */
export function pictureItems(picture: PictureFacts, copies: boolean): MenuEntry[] {
  return [
    ...(picture.here
      ? [
          { id: "copy-full-path", label: "Copy full path" },
          { id: "open-file", label: "Open in file viewer" },
        ]
      : []),
    { id: "save-image", label: "Save image…" },
    { id: "copy-image", label: "Copy image", disabled: !copies },
  ];
}

/** What the file manager is called here, as T3 Code names it ("Reveal in File Explorer" on Windows). */
export function revealLabel(platform: string): string {
  const normalized = platform.toLowerCase();
  if (normalized.includes("mac")) return "Reveal in Finder";
  if (normalized.includes("win")) return "Reveal in File Explorer";
  return "Reveal in Files";
}

/** A file that went with a message, on this computer: open it, show it in its folder, or name it. */
export function fileItems(platform: string): MenuEntry[] {
  return [
    { id: "open", label: "Open" },
    { id: "reveal", label: revealLabel(platform) },
    { id: "copy-path", label: "Copy path" },
  ];
}

/** The next entry the arrow keys go to (`step` 1 or -1), past the disabled ones and the lines; `-1` when none can be chosen. */
export function nextItem(rows: readonly MenuRow[], from: number, step: 1 | -1): number {
  const count = rows.length;
  for (let moved = 1; moved <= count; moved += 1) {
    const at = (((from + step * moved) % count) + count) % count;
    const row = rows[at];
    if (row?.kind === "entry" && row.entry.disabled !== true) return at;
  }
  return -1;
}

/**
 * Where a menu goes: at the pointer, moved back inside the window when it
 * would stick out (to the left of the pointer, or above it, when there is
 * no room to the right or below).
 */
export function menuPlace(
  at: { x: number; y: number },
  size: { width: number; height: number },
  window: { width: number; height: number },
  margin = 4,
): { left: number; top: number } {
  const fitsRight = at.x + size.width + margin <= window.width;
  const fitsBelow = at.y + size.height + margin <= window.height;
  const left = fitsRight ? at.x : Math.max(margin, Math.min(at.x - size.width, window.width - size.width - margin));
  const top = fitsBelow ? at.y : Math.max(margin, Math.min(at.y - size.height, window.height - size.height - margin));
  return { left: Math.max(margin, left), top: Math.max(margin, top) };
}

/**
 * Where a sub-menu goes, as T3 Code's: beside its entry (`entry`: its box)
 * to the right, or to the left when there is less room to the right than
 * it needs and more to the left; then kept inside the window.
 */
export function submenuPlace(
  entry: { left: number; right: number; top: number },
  size: { width: number; height: number },
  window: { width: number; height: number },
  margin = 4,
): { left: number; top: number } {
  const preferred = entry.right + margin;
  const roomLeft = entry.left - margin;
  const roomRight = window.width - preferred;
  const flip = size.width > roomRight && roomLeft > roomRight;
  const left = Math.min(Math.max(margin, flip ? roomLeft - size.width : preferred), Math.max(margin, window.width - size.width - margin));
  const top = Math.min(Math.max(margin, entry.top), Math.max(margin, window.height - size.height - margin));
  return { left, top };
}

/** The key that opens the menu of what has the keyboard: the Menu key, or Shift+F10. */
export function isMenuKey(event: KeyLike): boolean {
  if (event.key === "ContextMenu") return !event.ctrlKey && !event.altKey && !event.metaKey;
  return event.key === "F10" && event.shiftKey && !event.ctrlKey && !event.altKey && !event.metaKey;
}

/**
 * A key the web view would act on as a browser does, which means nothing in
 * Octet: F5 and Ctrl+R / Ctrl+Shift+R (reload the page, and lose what is on
 * screen), Ctrl+P (print), Ctrl+S (save the page; Ctrl+Shift+S is Octet's,
 * to put a message aside), Ctrl+U (the page's source), Ctrl+J (downloads)
 * and F7 (caret browsing). Ctrl+F, zooming and the developer tools are left
 * alone, and an Octet shortcut is never one.
 */
export function isBrowserKey(event: KeyLike): boolean {
  if (isOctetShortcut(event) || event.altGraph === true) return false;
  if (event.key === "F5" || event.key === "F7") return true;
  if (!event.ctrlKey || event.altKey || event.metaKey) return false;
  const key = event.key.toLowerCase();
  if (key === "r") return true;
  return !event.shiftKey && (key === "p" || key === "s" || key === "u" || key === "j");
}
