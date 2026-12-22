import { describe, expect, it } from "vitest";

import type { KeyLike } from "./browser";
import {
  fieldItems,
  fileItems,
  findEntry,
  isBrowserKey,
  isMenuKey,
  linkItems,
  menuPlace,
  menuRows,
  nativeItems,
  nextItem,
  pictureItems,
  projectItems,
  revealLabel,
  selectionItems,
  submenuPlace,
  targetOf,
  terminalItems,
  type FieldFacts,
  type FileFacts,
  type MenuEntry,
  type MenuRow,
  type PictureFacts,
  type ProjectFacts,
} from "./menu";

const FIELD: FieldFacts = { selected: true, readOnly: false, clipboard: "hello" };
const PROJECT: ProjectFacts = { project: "C:\\Users\\sam\\Projects\\shop-site", machine: null, starts: true, noProject: false };
const PICTURE: PictureFacts = { thread: "t1", path: "C:\\Users\\sam\\Pictures\\shot.png", name: "shot.png", here: true };
const FILE: FileFacts = { thread: "t1", path: "C:\\Users\\sam\\notes.txt", name: "notes.txt" };

const shown = (items: MenuEntry[]) => items.map((item) => (item.disabled === true ? `(${item.label})` : item.label));

/** A menu's rows in words: a line as "—", a sub-menu as "Name ▸ [ … ]". */
const drawn = (rows: MenuRow[]): string[] =>
  rows.map((row) =>
    row.kind === "separator"
      ? "—"
      : row.children !== null
        ? `${row.entry.label} ▸ [${drawn(row.children).join(", ")}]`
        : row.entry.disabled === true
          ? `(${row.entry.label})`
          : row.entry.label,
  );

describe("what the right-click was on", () => {
  it("takes the innermost that has a menu", () => {
    expect(targetOf({}).kind).toBe("none");
    expect(targetOf({ thread: "t1", project: PROJECT }).kind).toBe("thread");
    expect(targetOf({ project: PROJECT })).toEqual({ kind: "project", project: PROJECT });
    // A link inside a row is still a link; text selected there is copied.
    expect(targetOf({ link: "https://example.com", thread: "t1" })).toEqual({ kind: "link", href: "https://example.com" });
    expect(targetOf({ selection: "some words", thread: "t1" })).toEqual({ kind: "selection", text: "some words" });
    // A field and the terminal have their own text first.
    expect(targetOf({ field: FIELD, selection: "x", link: "https://example.com" }).kind).toBe("field");
    expect(targetOf({ terminal: { selected: false }, selection: "x" })).toEqual({ kind: "terminal", selected: false });
  });

  it("takes a picture as a picture, also inside selected text, and a sent file before its message", () => {
    expect(targetOf({ picture: PICTURE, selection: "x", thread: "t1" })).toEqual({ kind: "picture", picture: PICTURE });
    // A field (the message box) keeps its own menu over a picture waiting beside it.
    expect(targetOf({ field: FIELD, picture: PICTURE }).kind).toBe("field");
    expect(targetOf({ file: FILE, thread: "t1" })).toEqual({ kind: "file", file: FILE });
    // Text selected over a file's chip is copied.
    expect(targetOf({ file: FILE, selection: "notes" }).kind).toBe("selection");
  });
});

describe("the entries", () => {
  it("of a field follow what is selected and what is on the clipboard", () => {
    expect(shown(fieldItems(FIELD))).toEqual(["Cut", "Copy", "Paste", "Select all"]);
    expect(shown(fieldItems({ ...FIELD, selected: false }))).toEqual(["(Cut)", "(Copy)", "Paste", "Select all"]);
    // Paste is greyed while the clipboard is not known, and when it holds no text.
    expect(fieldItems({ ...FIELD, clipboard: undefined })[2]?.disabled).toBe(true);
    expect(fieldItems({ ...FIELD, clipboard: null })[2]?.disabled).toBe(true);
    expect(fieldItems({ ...FIELD, clipboard: "" })[2]?.disabled).toBe(true);
    // A field that cannot be changed is only copied from.
    expect(shown(fieldItems({ ...FIELD, readOnly: true }))).toEqual(["(Cut)", "Copy", "(Paste)", "Select all"]);
  });

  it("of a field are the system's own edit entries in the program", () => {
    expect(fieldItems(FIELD).map((item) => item.edit)).toEqual(["Cut", "Copy", "Paste", "SelectAll"]);
  });

  it("of the terminal copy only with something selected", () => {
    expect(shown(terminalItems(true))).toEqual(["Copy", "Paste"]);
    expect(shown(terminalItems(false))).toEqual(["Paste"]);
    // (The terminal pastes its own way: not the system's Ctrl+V.)
    expect(terminalItems(true).every((item) => item.edit === undefined)).toBe(true);
  });

  it("of a link, and of selected text", () => {
    expect(shown(linkItems())).toEqual(["Open link", "Copy link address"]);
    expect(shown(selectionItems())).toEqual(["Copy"]);
    expect(shown(selectionItems(true))).toEqual(["Copy", "Quote"]);
  });

  it("of a project's heading follow where the folder is", () => {
    expect(shown(projectItems(PROJECT, true))).toEqual(["New thread", "Copy path", "Open folder"]);
    // A folder of another computer is not opened from here; nor is any folder from a phone.
    expect(shown(projectItems({ ...PROJECT, machine: "pc2" }, true))).toEqual(["New thread", "Copy path"]);
    expect(shown(projectItems(PROJECT, false))).toEqual(["New thread", "Copy path"]);
    // Where no thread can be started from here.
    expect(shown(projectItems({ ...PROJECT, starts: false }, true))).toEqual(["Copy path", "Open folder"]);
    // The threads without a project have no one folder.
    expect(shown(projectItems({ ...PROJECT, project: "", noProject: true }, true))).toEqual(["New thread"]);
  });

  it("of a picture name and open its file only when it is on this computer", () => {
    expect(shown(pictureItems(PICTURE, true))).toEqual(["Copy full path", "Open in file viewer", "Save image…", "Copy image"]);
    // A picture of another computer's thread, or one seen from a phone: the picture itself only.
    expect(shown(pictureItems({ ...PICTURE, here: false }, true))).toEqual(["Save image…", "Copy image"]);
    // Where nothing can put a picture on the clipboard, Copy image is greyed.
    expect(shown(pictureItems(PICTURE, false))).toEqual(["Copy full path", "Open in file viewer", "Save image…", "(Copy image)"]);
  });

  it("of a sent file open it, show it in its folder, or copy its path, in the system's words", () => {
    expect(shown(fileItems("Win32 Mozilla/5.0 (Windows NT 10.0)"))).toEqual(["Open", "Reveal in File Explorer", "Copy path"]);
    expect(revealLabel("MacIntel")).toBe("Reveal in Finder");
    expect(revealLabel("Linux x86_64")).toBe("Reveal in Files");
  });
});

describe("a menu as it is drawn", () => {
  const entries: MenuEntry[] = [
    { id: "a", label: "A", separatorBefore: true },
    { id: "b", label: "B", separatorBefore: true },
    { id: "c", label: "C" },
    { id: "empty", label: "Empty", children: [] },
    {
      id: "sub",
      label: "Sub",
      separatorBefore: true,
      children: [
        { id: "s1", label: "One" },
        { id: "s2", label: "Two", disabled: true },
      ],
    },
    { id: "gone", label: "Gone", separatorBefore: true, children: [{ id: "g", label: "G", children: [] }] },
  ];

  it("puts lines between parts only, and leaves out a sub-menu with nothing in it", () => {
    expect(drawn(menuRows(entries))).toEqual(["A", "—", "B", "C", "—", "Sub ▸ [One, (Two)]"]);
    expect(menuRows([])).toEqual([]);
    expect(menuRows([{ id: "x", label: "X", children: [] }])).toEqual([]);
  });

  it("puts a line before the first entry that ends something, as T3 Code does", () => {
    expect(drawn(menuRows([{ id: "a", label: "A" }, { id: "d", label: "Delete", destructive: true }]))).toEqual(["A", "—", "Delete"]);
    // (Not when a line already began a part.)
    expect(
      drawn(
        menuRows([
          { id: "a", label: "A" },
          { id: "b", label: "B", separatorBefore: true },
          { id: "d", label: "Delete", destructive: true },
        ]),
      ),
    ).toEqual(["A", "—", "B", "Delete"]);
  });

  it("finds an entry inside a sub-menu, never a sub-menu itself", () => {
    expect(findEntry(entries, "s2")?.label).toBe("Two");
    expect(findEntry(entries, "sub")).toBeNull();
    expect(findEntry(entries, "nothing")).toBeNull();
  });

  it("is handed to the operating system with its own edit entries, lines and sub-menus", () => {
    const rows = menuRows<string>([
      ...fieldItems({ ...FIELD, selected: false }),
      { id: "checked", label: "Dark & light", checked: true, separatorBefore: true },
      { id: "more", label: "More", children: [{ id: "one", label: "One" }] },
    ]);
    expect(nativeItems(rows)).toEqual([
      // A disabled edit entry is a plain one, greyed: the system's own cannot be greyed.
      { id: "cut", text: "Cut", enabled: false },
      { id: "copy", text: "Copy", enabled: false },
      { item: "Paste", text: "Paste" },
      { item: "SelectAll", text: "Select all" },
      { item: "Separator" },
      // A "&" is doubled, or Windows takes it for a shortcut's key.
      { id: "checked", text: "Dark && light", enabled: true, checked: true },
      { id: "more", text: "More", enabled: true, items: [{ id: "one", text: "One", enabled: true }] },
    ]);
  });
});

describe("moving in the menu", () => {
  const rows = menuRows([
    { id: "a", label: "A" },
    { id: "b", label: "B", disabled: true },
    { id: "c", label: "C", separatorBefore: true },
  ]);

  it("passes over what cannot be chosen and the lines, round the ends", () => {
    expect(nextItem(rows, -1, 1)).toBe(0);
    expect(nextItem(rows, 0, 1)).toBe(3);
    expect(nextItem(rows, 3, 1)).toBe(0);
    expect(nextItem(rows, 0, -1)).toBe(3);
    expect(nextItem(menuRows([{ id: "x", label: "X", disabled: true }]), -1, 1)).toBe(-1);
  });

  it("stays inside the window", () => {
    const window = { width: 800, height: 600 };
    const size = { width: 200, height: 150 };
    expect(menuPlace({ x: 100, y: 100 }, size, window)).toEqual({ left: 100, top: 100 });
    // No room to the right or below: to the left of the pointer, and above it.
    expect(menuPlace({ x: 750, y: 580 }, size, window)).toEqual({ left: 550, top: 430 });
    // Bigger than the room on either side: against the edge.
    expect(menuPlace({ x: 10, y: 10 }, { width: 900, height: 100 }, window).left).toBe(4);
  });

  it("opens a sub-menu beside its entry, to the left when the right has no room", () => {
    const window = { width: 800, height: 600 };
    const size = { width: 180, height: 120 };
    expect(submenuPlace({ left: 100, right: 300, top: 50 }, size, window)).toEqual({ left: 304, top: 50 });
    expect(submenuPlace({ left: 500, right: 700, top: 50 }, size, window)).toEqual({ left: 316, top: 50 });
    // Kept inside the window at the bottom.
    expect(submenuPlace({ left: 100, right: 300, top: 560 }, size, window).top).toBe(476);
  });
});

const key = (key: string, more: Partial<KeyLike> = {}): KeyLike => ({
  key,
  ctrlKey: false,
  altKey: false,
  metaKey: false,
  shiftKey: false,
  ...more,
});

describe("the keys", () => {
  it("open the menu with the Menu key or Shift+F10", () => {
    expect(isMenuKey(key("ContextMenu"))).toBe(true);
    expect(isMenuKey(key("F10", { shiftKey: true }))).toBe(true);
    expect(isMenuKey(key("F10"))).toBe(false);
    expect(isMenuKey(key("F10", { shiftKey: true, ctrlKey: true }))).toBe(false);
  });

  it("of the browser do nothing in the program", () => {
    for (const pressed of [
      key("F5"),
      key("F5", { ctrlKey: true }),
      key("F7"),
      key("r", { ctrlKey: true }),
      key("R", { ctrlKey: true, shiftKey: true }),
      key("p", { ctrlKey: true }),
      key("s", { ctrlKey: true }),
      key("u", { ctrlKey: true }),
      key("j", { ctrlKey: true }),
    ]) {
      expect(isBrowserKey(pressed)).toBe(true);
    }
  });

  it("never take one of Octet's, nor search, zoom or the developer tools", () => {
    for (const pressed of [
      // Octet's own.
      key("S", { ctrlKey: true, shiftKey: true }),
      key("n", { ctrlKey: true }),
      key("k", { ctrlKey: true }),
      key(",", { ctrlKey: true }),
      key("m", { ctrlKey: true }),
      key("`", { ctrlKey: true }),
      key("'", { ctrlKey: true }),
      key("F", { ctrlKey: true, shiftKey: true }),
      key("F6"),
      key("c", { ctrlKey: true }),
      key("v", { ctrlKey: true }),
      // Left to the web view.
      key("f", { ctrlKey: true }),
      key("+", { ctrlKey: true }),
      key("-", { ctrlKey: true }),
      key("0", { ctrlKey: true }),
      key("I", { ctrlKey: true, shiftKey: true }),
      key("J", { ctrlKey: true, shiftKey: true }),
      key("F12"),
      // Typing: AltGr, and plain letters.
      key("r"),
      key("s", { ctrlKey: true, altKey: true, altGraph: true }),
    ]) {
      expect(isBrowserKey(pressed)).toBe(false);
    }
  });
});
