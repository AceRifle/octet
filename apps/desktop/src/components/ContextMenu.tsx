// Octet's right-click menu (lib/menu.ts says what it offers). One listener
// for the whole page: the web view's own menu never shows, and where Octet
// has nothing to offer nothing shows at all. In the program the operating
// system draws the menu (lib/showmenu.ts); elsewhere this page draws it, as
// T3 Code's own fallback does (a panel, lines between parts, sub-menus
// opening to the side). The Menu key and Shift+F10 open it for what has the
// keyboard. On a phone the long press is left as it is (its own menu
// selects and copies text).
//
// The browser's own keys (reload, print, save the page, …) are kept from
// the program here as well; the development page in a browser keeps them.

import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";

import { copyText } from "../lib/clipboard";
import {
  fieldItems,
  fileItems,
  isBrowserKey,
  isMenuKey,
  linkItems,
  menuPlace,
  menuRows,
  nextItem,
  pictureItems,
  projectItems,
  selectionItems,
  submenuPlace,
  targetOf,
  terminalItems,
  type FieldFacts,
  type FileFacts,
  type Found,
  type MenuEntry,
  type MenuRow,
  type MenuTarget,
  type PictureFacts,
  type ProjectFacts,
} from "../lib/menu";
import { atTheComputer, onPhone } from "../lib/phone";
import { pageCopiesPictures } from "../lib/pictures";
import { formatQuote, isInsideThinking, rangeTouchesThinking } from "../lib/quote";
import { drawMenusWith, nativeMenus, pageMenuShown, showMenu, type MenuAsk } from "../lib/showmenu";
import {
  askToRelocateProject,
  askToRemoveProject,
  clipboardText,
  copyPicture,
  getState,
  newConversation,
  newThread,
  openAttached,
  openFolder,
  openLink,
  openProject,
  savePicture,
} from "../lib/store";
import { runThreadAction, threadEntriesOf } from "../lib/threadactions";
import type { ThreadAction } from "../lib/threadmenu";
import { addToUnsent } from "../lib/unsent";
import { Icon } from "./ui";
import { terminalAt, type TerminalReach } from "./TerminalPane";

/** A field text is typed in (not a checkbox, a button or a slider). */
type Field = HTMLInputElement | HTMLTextAreaElement;

const TEXT_INPUTS = new Set(["text", "search", "url", "email", "tel", "password", "number", ""]);

function fieldOf(element: Element): Field | null {
  const field = element.closest("input, textarea");
  if (field instanceof HTMLTextAreaElement) return field;
  if (field instanceof HTMLInputElement && TEXT_INPUTS.has(field.type)) return field;
  return null;
}

/** Where a field's selection was when the menu opened: the page's menu takes the keyboard, and gives it back. */
interface FieldAt {
  field: Field;
  start: number;
  end: number;
}

function selectionIn(field: Field): { start: number; end: number } {
  // (A number field has no selection to ask about: it says so by throwing, or by `null`.)
  try {
    const start = field.selectionStart ?? 0;
    return { start, end: field.selectionEnd ?? start };
  } catch {
    return { start: 0, end: 0 };
  }
}

/** The page's selected text, when `element` is inside it. */
function selectionAround(element: Element): string | null {
  const selection = window.getSelection();
  if (selection === null || selection.isCollapsed || selection.rangeCount === 0) return null;
  const text = selection.toString();
  if (text.trim() === "") return null;
  for (let index = 0; index < selection.rangeCount; index += 1) {
    if (selection.getRangeAt(index).intersectsNode(element)) return text;
  }
  return null;
}

/** A link that leaves the app: one with an address of the web or for mail. */
function linkOf(element: Element): string | null {
  const link = element.closest("a[href]");
  if (!(link instanceof HTMLAnchorElement)) return null;
  return /^(https?:|mailto:)/i.test(link.href) ? link.href : null;
}

function projectOf(element: Element): ProjectFacts | null {
  const head = element.closest("[data-project]");
  if (!(head instanceof HTMLElement)) return null;
  const machine = head.dataset.projectMachine ?? "";
  return {
    project: head.dataset.project ?? "",
    machine: machine === "" ? null : machine,
    starts: head.dataset.projectStarts === "yes",
    noProject: head.dataset.noProject === "yes",
    pages: head.dataset.projectPages === "yes",
    change: head.dataset.projectChange === "yes",
    missing: head.dataset.projectMissing === "yes",
    relocate: head.dataset.projectRelocate === "yes",
  };
}

/** A picture (`data-picture-path`, see `Attachments`): sent, waiting in the message box, or shown large. */
function pictureOf(element: Element): PictureFacts | null {
  const holder = element.closest("[data-picture-path]");
  if (!(holder instanceof HTMLElement)) return null;
  const thread = holder.dataset.pictureThread ?? "";
  return {
    thread: thread === "" ? null : thread,
    path: holder.dataset.picturePath ?? "",
    name: holder.dataset.pictureName ?? "",
    here: holder.dataset.pictureHere === "yes",
  };
}

/** A file that went with a message, on this computer (`data-file-path`). */
function fileOf(element: Element): FileFacts | null {
  const holder = element.closest("[data-file-path]");
  if (!(holder instanceof HTMLElement)) return null;
  return { thread: holder.dataset.fileThread ?? "", path: holder.dataset.filePath ?? "", name: holder.dataset.fileName ?? "" };
}

/** What the menu works on, besides what it shows. */
interface Context {
  target: MenuTarget;
  field: FieldAt | null;
  terminal: TerminalReach | null;
  /** The card that was clicked (its own click opens the thread, also a search result of another computer). */
  row: HTMLElement | null;
}

/** Everything the menu needs about `element`, the innermost that has a menu first. */
function contextOf(element: Element): Context {
  const terminal = terminalAt(element);
  const found: Found = {};
  let field: FieldAt | null = null;
  if (terminal !== null) {
    found.terminal = { selected: terminal.selection() !== "" };
  } else {
    const box = fieldOf(element);
    if (box !== null) {
      const { start, end } = selectionIn(box);
      // (A password is neither shown nor copied.)
      const selected = end > start && !(box instanceof HTMLInputElement && box.type === "password");
      const facts: FieldFacts = { selected, readOnly: box.readOnly || box.disabled, clipboard: undefined };
      found.field = facts;
      field = { field: box, start, end };
    }
  }
  found.link = linkOf(element);
  found.picture = pictureOf(element);
  found.file = fileOf(element);
  found.selection = selectionAround(element);
  if (found.selection !== null && element.closest(".transcript") !== null && getState().selected !== null) {
    const selection = window.getSelection();
    const transcript = element.closest(".transcript");
    let touchesThinking = isInsideThinking(element);
    if (!touchesThinking && selection !== null) {
      for (let index = 0; index < selection.rangeCount; index += 1) {
        if (rangeTouchesThinking(selection.getRangeAt(index), transcript)) {
          touchesThinking = true;
          break;
        }
      }
    }
    if (!touchesThinking) {
      found.selectionInTranscript = true;
    }
  }
  const row = element.closest("[data-thread-id]");
  found.thread = row instanceof HTMLElement ? (row.dataset.threadId ?? null) : null;
  found.project = projectOf(element);
  return { target: targetOf(found), field, terminal, row: row instanceof HTMLElement ? row : null };
}

/** The platform, for the file manager's name. */
function platform(): string {
  return typeof navigator === "undefined" ? "" : `${navigator.platform} ${navigator.userAgent}`;
}

function itemsOf(target: MenuTarget): MenuEntry[] {
  switch (target.kind) {
    case "field":
      return fieldItems(target.field);
    case "terminal":
      return terminalItems(target.selected);
    case "link":
      return linkItems();
    case "picture":
      return pictureItems(target.picture, nativeMenus() || pageCopiesPictures());
    case "selection":
      return selectionItems(target.inTranscript === true);
    case "file":
      return fileItems(platform());
    case "thread": {
      const entries = threadEntriesOf(getState(), target.thread);
      // A search result of a thread this window does not have yet can only be opened.
      return entries.length === 0 ? [{ id: "open", label: "Open" }] : entries;
    }
    case "project":
      return projectItems(target.project, atTheComputer());
    case "none":
      return [];
  }
}

/** Put the keyboard back in the field, with what was selected in it. */
function backInField(at: FieldAt): void {
  at.field.focus();
  try {
    at.field.setSelectionRange(at.start, at.end);
  } catch {
    // (A field without a selection, such as a number field.)
  }
}

/**
 * Paste text into a field the way Ctrl+V does: the field's own handling of
 * a paste comes first (a very large paste in the message box goes as a
 * file, lib/paste.ts); otherwise the text is typed in where the caret is.
 * (In the program the system's own Paste is Ctrl+V itself.)
 */
function pasteInto(at: FieldAt, text: string): void {
  backInField(at);
  let handled = false;
  try {
    const data = new DataTransfer();
    data.setData("text/plain", text);
    const event = new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true });
    handled = !at.field.dispatchEvent(event);
  } catch {
    // A web view that cannot make such an event: the text is typed in.
  }
  if (!handled) document.execCommand("insertText", false, text);
}

async function copyFromField(at: FieldAt, cut: boolean): Promise<void> {
  backInField(at);
  if (document.execCommand(cut ? "cut" : "copy")) return;
  // A web view that does not do it itself: the text goes to the clipboard, and (to cut) out of the field.
  if ((await copyText(at.field.value.slice(at.start, at.end))) && cut) document.execCommand("delete");
}

function run(context: Context, id: string, clipboard: string | null | undefined): void {
  const { target, field, terminal } = context;
  switch (target.kind) {
    case "field":
      if (field === null) return;
      if (id === "cut" || id === "copy") void copyFromField(field, id === "cut");
      else if (id === "paste" && typeof clipboard === "string") pasteInto(field, clipboard);
      else if (id === "select-all") {
        field.field.focus();
        field.field.select();
      }
      return;
    case "terminal":
      if (terminal === null) return;
      if (id === "copy") void copyText(terminal.selection());
      else if (id === "paste") {
        void clipboardText().then((text) => {
          if (text !== null) terminal.paste(text);
        });
      }
      return;
    case "link":
      if (id === "open-link") void openLink(target.href);
      else if (id === "copy-link") void copyText(target.href.replace(/^mailto:/i, ""));
      return;
    case "picture": {
      const { thread, path, name } = target.picture;
      if (id === "copy-full-path") void copyText(path);
      else if (id === "open-file") void openAttached(thread, path, false);
      else if (id === "save-image") void savePicture(thread, path, name);
      else if (id === "copy-image") void copyPicture(thread, path);
      return;
    }
    case "selection":
      if (id === "copy") void copyText(target.text);
      else if (id === "quote") {
        const threadId = getState().selected;
        const quoted = formatQuote(target.text);
        if (threadId !== null && quoted !== "") {
          addToUnsent(threadId, quoted);
          const composer = document.querySelector<HTMLTextAreaElement>(".composer-field textarea");
          if (composer) {
            composer.focus();
            composer.setSelectionRange(composer.value.length, composer.value.length);
          }
        }
      }
      return;
    case "file": {
      const { thread, path } = target.file;
      if (id === "open" || id === "reveal") void openAttached(thread, path, id === "reveal");
      else if (id === "copy-path") void copyText(path);
      return;
    }
    case "thread":
      // "Open" is the card's own click: a search result of another computer opens as it does.
      if (id === "open") {
        if (context.row !== null) context.row.click();
        else runThreadAction(getState(), target.thread, "open");
        return;
      }
      runThreadAction(getState(), target.thread, id as ThreadAction);
      return;
    case "project": {
      const { project, machine, noProject } = target.project;
      if (id === "new-thread") {
        if (noProject) newConversation(machine);
        else newThread(project, machine);
      } else if (id === "open-folder") void openFolder(project);
      else if (id === "copy-path") void copyText(project);
      else if (id === "project-settings") openProject(project, machine);
      else if (id === "relocate-project") void askToRelocateProject(project, machine);
      else if (id === "remove-project") void askToRemoveProject(project, machine);
      return;
    }
    case "none":
      return;
  }
}

/** The clipboard's text for Paste, without waiting long for it (a browser may ask the person first). */
function clipboardSoon(): Promise<string | null | undefined> {
  return Promise.race([clipboardText(), new Promise<undefined>((resolve) => setTimeout(() => resolve(undefined), 400))]);
}

/** Show the menu of what `element` is; `false` when there is none. */
function openFor(element: Element, at: { x: number; y: number }, how: { byKey: boolean; atPointer: boolean }): boolean {
  const context = contextOf(element);
  if (itemsOf(context.target).length === 0) return false;
  void (async () => {
    let target = context.target;
    let clipboard: string | null | undefined;
    // Paste in a field needs the text first: it is greyed when there is none.
    if (target.kind === "field" && !target.field.readOnly) {
      clipboard = await clipboardSoon();
      target = { kind: "field", field: { ...target.field, clipboard } };
    }
    const entries = itemsOf(target);
    await showMenu({ entries, at, ...how, onChoose: (id) => run(context, id, clipboard) });
  })();
  return true;
}

/** Open the menu of what a button is part of (a project heading's "…"), under the button. */
export function openMenuAt(button: HTMLElement): void {
  const rect = button.getBoundingClientRect();
  openFor(button, { x: rect.left, y: rect.bottom }, { byKey: false, atPointer: false });
}

/** Keeps the browser's own keys from the program (`isBrowserKey`); the development page in a browser keeps them. */
function useNoBrowserKeys(): void {
  useEffect(() => {
    if (!("__TAURI_INTERNALS__" in window)) return;
    const onKey = (event: KeyboardEvent) => {
      const altGraph = event.getModifierState?.("AltGraph") === true;
      if (isBrowserKey({ key: event.key, code: event.code, ctrlKey: event.ctrlKey, altKey: event.altKey, metaKey: event.metaKey, shiftKey: event.shiftKey, altGraph })) {
        event.preventDefault();
      }
    };
    // (After the page's own handlers: the browser pane sends F5 to its page first.)
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}

/** The page's menu that is open, with a number of its own (each opening is a menu of its own). */
interface Shown {
  ask: MenuAsk;
  id: number;
}

let opened = 0;

export function ContextMenu() {
  const [shown, setShown] = useState<Shown | null>(null);
  useNoBrowserKeys();

  useEffect(() => {
    drawMenusWith((ask) => setShown({ ask, id: ++opened }));
    return () => drawMenusWith(null);
  }, []);

  useEffect(() => {
    /** When the Menu key opened it: the `contextmenu` the web view sends after the key is the same request. */
    let byKeyAt = 0;
    const onMenu = (event: MouseEvent) => {
      // A phone keeps its own long press (known once the page has its program).
      // (Nor where a part of the page has a right-click of its own: the browser pane sends it to its page.)
      if (onPhone() || event.defaultPrevented) return;
      // The web view's own menu never shows.
      event.preventDefault();
      if (Date.now() - byKeyAt < 600) return;
      if (event.target instanceof Element && event.target.closest(".context-menu") !== null) return;
      if (!(event.target instanceof Element)) {
        setShown(null);
        return;
      }
      if (!openFor(event.target, { x: event.clientX, y: event.clientY }, { byKey: false, atPointer: true })) setShown(null);
    };
    const onKey = (event: KeyboardEvent) => {
      if (onPhone() || event.defaultPrevented) return;
      if (!isMenuKey({ key: event.key, ctrlKey: event.ctrlKey, altKey: event.altKey, metaKey: event.metaKey, shiftKey: event.shiftKey })) {
        return;
      }
      const focused = document.activeElement;
      if (!(focused instanceof HTMLElement) || focused === document.body) return;
      // The card, heading, picture or file that has the keyboard, or a field: the menu opens at it.
      const holder =
        focused.closest("[data-thread-id], [data-project], [data-picture-path], [data-file-path]") ??
        (fieldOf(focused) !== null ? focused : null);
      if (holder === null) return;
      const rect = holder.getBoundingClientRect();
      if (openFor(focused, { x: rect.left + Math.min(24, rect.width / 2), y: rect.bottom }, { byKey: true, atPointer: false })) {
        event.preventDefault();
        byKeyAt = Date.now();
      }
    };
    document.addEventListener("contextmenu", onMenu);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("contextmenu", onMenu);
      document.removeEventListener("keydown", onKey);
    };
  }, []);

  useEffect(() => {
    pageMenuShown(shown !== null);
  }, [shown]);

  if (shown === null) return null;
  return (
    <PageMenu
      key={shown.id}
      ask={shown.ask}
      onClose={() => {
        setShown(null);
        shown.ask.onClose?.();
      }}
    />
  );
}

/** One level of the page's menu: the menu itself, or a sub-menu beside the entry that opened it. */
interface Level {
  rows: MenuRow[];
  /** The box of the entry that opened it; `null` for the menu itself. */
  from: { left: number; right: number; top: number } | null;
}

/**
 * The page's own menu, as T3 Code draws its fallback: a panel with rows,
 * lines between parts, sub-menus opening to the side, an entry that ends
 * something in the danger colour. The arrow keys move (right opens a
 * sub-menu, left closes it), Enter chooses, Escape closes one level, Tab
 * closes it all.
 */
function PageMenu({ ask, onClose }: { ask: MenuAsk; onClose: () => void }) {
  const first = useMemo(() => menuRows(ask.entries), [ask]);
  const [levels, setLevels] = useState<Level[]>([{ rows: first, from: null }]);
  /** The entry each level is on (`-1`: none). */
  const [active, setActive] = useState<number[]>(() => [ask.byKey ? nextItem(first, -1, 1) : -1]);
  /** The level the keyboard is in. */
  const [depth, setDepth] = useState(0);
  const [before] = useState(() => (document.activeElement instanceof HTMLElement ? document.activeElement : null));
  const boxes = useRef<(HTMLDivElement | null)[]>([]);
  const buttons = useRef<Map<string, HTMLButtonElement>>(new Map());
  const [places, setPlaces] = useState<({ left: number; top: number } | null)[]>([null]);

  useLayoutEffect(() => {
    const next = levels.map((level, index) => {
      const box = boxes.current[index];
      if (box === null || box === undefined) return null;
      const { width, height } = box.getBoundingClientRect();
      const view = { width: window.innerWidth, height: window.innerHeight };
      return level.from === null ? menuPlace(ask.at, { width, height }, view) : submenuPlace(level.from, { width, height }, view);
    });
    setPlaces(next);
  }, [levels, ask.at]);

  // The keyboard goes to the entry it is on, or to the menu itself.
  useEffect(() => {
    const at = active[depth] ?? -1;
    if (at >= 0) buttons.current.get(`${depth}:${at}`)?.focus({ preventScroll: true });
    else if (places[depth] !== null) boxes.current[depth]?.focus({ preventScroll: true });
  }, [active, depth, places]);

  /** Closed without choosing: the keyboard goes back where it was. */
  const dismiss = () => {
    onClose();
    if (before?.isConnected) before.focus({ preventScroll: true });
  };
  const choose = (entry: MenuEntry) => {
    if (entry.disabled === true) return;
    onClose();
    if (before?.isConnected) before.focus({ preventScroll: true });
    ask.onChoose(entry.id);
  };

  // It closes on a click elsewhere, a scroll, a change of the window's size, or the window losing focus.
  const done = useRef(dismiss);
  done.current = dismiss;
  useEffect(() => {
    const inside = (target: EventTarget | null) => target instanceof Node && boxes.current.some((box) => box?.contains(target) === true);
    const away = (event: Event) => {
      if (!inside(event.target)) done.current();
    };
    const close = () => done.current();
    document.addEventListener("mousedown", away, true);
    document.addEventListener("scroll", away, true);
    window.addEventListener("resize", close);
    window.addEventListener("blur", close);
    return () => {
      document.removeEventListener("mousedown", away, true);
      document.removeEventListener("scroll", away, true);
      window.removeEventListener("resize", close);
      window.removeEventListener("blur", close);
    };
  }, []);

  /** Open the sub-menu of the entry at `index` of `level` (closing any deeper one). */
  const openSub = (level: number, index: number, focusFirst: boolean) => {
    const row = levels[level]?.rows[index];
    if (row?.kind !== "entry" || row.children === null) return;
    const button = buttons.current.get(`${level}:${index}`);
    const rect = button?.getBoundingClientRect();
    const from = rect === undefined ? { left: 0, right: 0, top: 0 } : { left: rect.left, right: rect.right, top: rect.top };
    const children = row.children;
    setLevels((now) => [...now.slice(0, level + 1), { rows: children, from }]);
    setPlaces((now) => [...now.slice(0, level + 1), null]);
    setActive((now) => [...now.slice(0, level), index, focusFirst ? nextItem(children, -1, 1) : -1]);
    if (focusFirst) setDepth(level + 1);
  };
  /** Close the levels below `level`. */
  const closeBelow = (level: number) => {
    setLevels((now) => now.slice(0, level + 1));
    setActive((now) => now.slice(0, level + 1));
    setPlaces((now) => now.slice(0, level + 1));
  };

  const onKey = (level: number) => (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    const rows = levels[level]?.rows ?? [];
    const at = active[level] ?? -1;
    const row = at >= 0 ? rows[at] : undefined;
    const move = (to: number) => {
      if (to < 0) return;
      closeBelow(level);
      setActive((now) => [...now.slice(0, level), to]);
      setDepth(level);
    };
    switch (event.key) {
      case "ArrowDown":
        move(nextItem(rows, at, 1));
        break;
      case "ArrowUp":
        move(nextItem(rows, at < 0 ? rows.length : at, -1));
        break;
      case "Home":
        move(nextItem(rows, -1, 1));
        break;
      case "End":
        move(nextItem(rows, rows.length, -1));
        break;
      case "ArrowRight":
        if (row?.kind === "entry" && row.children !== null && row.entry.disabled !== true) openSub(level, at, true);
        else return;
        break;
      case "Enter":
      case " ":
        if (row?.kind !== "entry") break;
        if (row.children !== null) {
          if (row.entry.disabled !== true) openSub(level, at, true);
        } else choose(row.entry);
        break;
      case "ArrowLeft":
      case "Escape":
        if (level === 0) {
          if (event.key === "Escape") dismiss();
          else return;
        } else {
          closeBelow(level - 1);
          setDepth(level - 1);
        }
        break;
      case "Tab":
        dismiss();
        break;
      default:
        return;
    }
    event.preventDefault();
    event.stopPropagation();
  };

  return (
    <>
      {levels.map((level, depthOf) => {
        const place = places[depthOf] ?? null;
        return (
          <div
            key={depthOf}
            ref={(element) => {
              boxes.current[depthOf] = element;
            }}
            className="context-menu"
            role="menu"
            tabIndex={-1}
            aria-label={depthOf === 0 ? "Context menu" : undefined}
            style={place === null ? { left: ask.at.x, top: ask.at.y, visibility: "hidden" } : place}
            onKeyDown={onKey(depthOf)}
            onContextMenu={(event) => event.preventDefault()}
          >
            {level.rows.map((row, index) => {
              if (row.kind === "separator") return <div key={`line-${index}`} className="context-separator" role="separator" />;
              const { entry } = row;
              const disabled = entry.disabled === true;
              const sub = row.children !== null;
              const danger = entry.destructive === true && !sub;
              const on = active[depthOf] === index;
              return (
                <button
                  key={entry.id}
                  ref={(element) => {
                    if (element === null) buttons.current.delete(`${depthOf}:${index}`);
                    else buttons.current.set(`${depthOf}:${index}`, element);
                  }}
                  type="button"
                  role={entry.checked !== undefined ? "menuitemcheckbox" : "menuitem"}
                  className={`context-item ${on ? "context-item-active" : ""} ${danger ? "context-item-danger" : ""}`}
                  tabIndex={on ? 0 : -1}
                  disabled={disabled}
                  aria-disabled={disabled ? true : undefined}
                  aria-checked={entry.checked !== undefined ? entry.checked : undefined}
                  aria-haspopup={sub ? "menu" : undefined}
                  aria-expanded={sub ? levels[depthOf + 1] !== undefined && on : undefined}
                  // The pointer moves the keyboard's place along, and opens a sub-menu; a disabled entry is passed over.
                  onMouseEnter={() => {
                    if (disabled) return;
                    setDepth(depthOf);
                    if (sub) openSub(depthOf, index, false);
                    else {
                      closeBelow(depthOf);
                      setActive((now) => [...now.slice(0, depthOf), index]);
                    }
                  }}
                  // (A field keeps its selection until an entry is chosen.)
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => {
                    if (sub) openSub(depthOf, index, true);
                    else choose(entry);
                  }}
                >
                  {entry.checked !== undefined && (
                    <span className="context-check" aria-hidden="true">
                      {entry.checked && <Icon name="check" size={16} />}
                    </span>
                  )}
                  <span className="context-label">{entry.label}</span>
                  {sub && <Icon name="right" size={16} className="context-chevron" />}
                </button>
              );
            })}
          </div>
        );
      })}
    </>
  );
}
