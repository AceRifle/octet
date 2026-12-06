import { describe, expect, it } from "vitest";

import { CLEAR_CHOICE } from "./commands";
import { findEntry, menuRows, type MenuRow } from "./menu";
import { needsPage, threadMenu, WAIT_WORDS, type ThreadAction, type ThreadFacts } from "./threadmenu";

/** A thread of this computer, idle, that can be changed from here. */
const HERE: ThreadFacts = {
  archived: false,
  topLevel: true,
  pinned: false,
  busy: false,
  change: true,
  copyRead: false,
  opens: true,
  atComputer: true,
  saving: false,
  canContinue: false,
  clears: true,
  noProject: false,
  pullRequest: false,
  branch: false,
  deletes: false,
};

/** A menu's rows in words: a line as "—", a sub-menu as "Name ▸ [ … ]", a greyed entry in brackets. */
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

const shown = (facts: ThreadFacts) => drawn(menuRows(threadMenu(facts)));

const MORE = `More ▸ [Save conversation as a file, Project notes, Free up memory, ${CLEAR_CHOICE}]`;

describe("the thread menu", () => {
  it("is T3 Code's for a thread of this computer: its parts between lines, the rest in sub-menus", () => {
    expect(shown(HERE)).toEqual([
      "Pin thread",
      "—",
      "Rename thread",
      "Mark unread",
      "Fork thread",
      "—",
      "Copy ▸ [Path, Thread ID]",
      "Open ▸ [Folder]",
      MORE,
      "—",
      "Archive thread",
    ]);
    // No Delete: an engine without `thread_delete` keeps every thread.
    expect(JSON.stringify(threadMenu(HERE))).not.toContain("Delete");
  });

  it("ends with Delete after Archive thread, where the engine can delete", () => {
    const deletes = { ...HERE, deletes: true };
    expect(shown(deletes).slice(-3)).toEqual(["—", "Archive thread", "Delete"]);
    expect(findEntry(threadMenu(deletes), "delete")).toMatchObject({ label: "Delete", destructive: true });
    // Not held back while the AI works: the engine stops it first.
    expect(shown({ ...deletes, busy: true }).slice(-3)).toEqual(["—", `(Archive thread ${WAIT_WORDS})`, "Delete"]);
    expect(findEntry(threadMenu({ ...deletes, busy: true }), "delete")?.disabled).not.toBe(true);
    // A sub-agent's thread, as Archive thread.
    expect(shown({ ...deletes, topLevel: false }).at(-1)).toBe("Delete");
  });

  it("has Unarchive thread and Delete in the last part for an archived thread", () => {
    expect(shown({ ...HERE, archived: true, deletes: true })).toEqual([
      "Rename thread",
      "Fork thread",
      "—",
      "Copy ▸ [Path, Thread ID]",
      "Open ▸ [Folder]",
      MORE,
      "—",
      "Unarchive thread",
      "Delete",
    ]);
  });

  it("has no Delete where the thread cannot be changed from here", () => {
    // A device that may only look.
    expect(shown({ ...HERE, deletes: true, change: false, opens: false })).not.toContain("Delete");
    // Connect's copy of a computer that is off.
    expect(shown({ ...HERE, deletes: true, change: false, copyRead: true, opens: false, canContinue: true })).not.toContain("Delete");
  });

  it("says Unpin for a pinned thread, and pins or marks unread only a thread of its own", () => {
    expect(shown({ ...HERE, pinned: true })[0]).toBe("Unpin thread");
    expect(shown({ ...HERE, topLevel: false, pinned: true })[0]).toBe("Rename thread");
    expect(shown({ ...HERE, topLevel: false })).not.toContain("Mark unread");
  });

  it("greys what needs the AI to be done while it works, and says why in its words", () => {
    expect(shown({ ...HERE, busy: true })).toEqual([
      "Pin thread",
      "—",
      "Rename thread",
      "Mark unread",
      `(Fork thread ${WAIT_WORDS})`,
      "—",
      "Copy ▸ [Path, Thread ID]",
      "Open ▸ [Folder]",
      `More ▸ [Save conversation as a file, Project notes, (Free up memory ${WAIT_WORDS}), (${CLEAR_CHOICE} ${WAIT_WORDS})]`,
      "—",
      `(Archive thread ${WAIT_WORDS})`,
    ]);
    expect(WAIT_WORDS).toBe("(wait for the AI)");
  });

  it("has no pin, no Mark unread and offers Unarchive thread for an archived thread", () => {
    expect(shown({ ...HERE, archived: true })).toEqual([
      "Rename thread",
      "Fork thread",
      "—",
      "Copy ▸ [Path, Thread ID]",
      "Open ▸ [Folder]",
      MORE,
      "—",
      "Unarchive thread",
    ]);
  });

  it("follows what can be done from here", () => {
    // A device that may only look: nothing that changes the thread, and an empty Open goes.
    expect(shown({ ...HERE, change: false, opens: false })).toEqual([
      "Mark unread",
      "—",
      "Copy ▸ [Path, Thread ID]",
      "More ▸ [Save conversation as a file]",
    ]);
    // Connect's copy of a computer that is off: only reading, and continuing elsewhere.
    expect(shown({ ...HERE, change: false, copyRead: true, opens: false, canContinue: true })).toEqual([
      "Continue on…",
      "—",
      "Copy ▸ [Path, Thread ID]",
    ]);
    expect(shown({ ...HERE, canContinue: true })).toContain("Continue on…");
    // A phone saves no file and opens no folder.
    expect(shown({ ...HERE, atComputer: false, opens: false })).toEqual([
      "Pin thread",
      "—",
      "Rename thread",
      "Mark unread",
      "Fork thread",
      "—",
      "Copy ▸ [Path, Thread ID]",
      `More ▸ [Project notes, Free up memory, ${CLEAR_CHOICE}]`,
      "—",
      "Archive thread",
    ]);
    // An engine without `clear`.
    expect(shown({ ...HERE, clears: false })).toContain("More ▸ [Save conversation as a file, Project notes, Free up memory]");
    // Saving already: shown, but not twice at once.
    expect(findEntry(threadMenu({ ...HERE, saving: true }), "save")).toMatchObject({ label: "Saving conversation…", disabled: true });
  });

  it("keeps no project's notes for a thread without a project", () => {
    expect(shown({ ...HERE, noProject: true })).toContain(`More ▸ [Save conversation as a file, Free up memory, ${CLEAR_CHOICE}]`);
  });

  it("copies the branch and the pull request, and opens the pull request, when there are ones", () => {
    const both = shown({ ...HERE, branch: true, pullRequest: true });
    expect(both).toContain("Copy ▸ [Path, Branch, Pull request link, Thread ID]");
    expect(both).toContain("Open ▸ [Folder, Pull request]");
    expect(shown({ ...HERE, branch: true })).toContain("Copy ▸ [Path, Branch, Thread ID]");
    // A device that may only look, and Connect's copy, may open and copy it too.
    expect(shown({ ...HERE, pullRequest: true, change: false, opens: false })).toEqual([
      "Mark unread",
      "—",
      "Copy ▸ [Path, Pull request link, Thread ID]",
      "Open ▸ [Pull request]",
      "More ▸ [Save conversation as a file]",
    ]);
  });

  it("marks what is done on the thread's page", () => {
    const all: ThreadAction[] = [
      "open",
      "pin",
      "rename",
      "unread",
      "fork",
      "continue",
      "copy-path",
      "copy-branch",
      "copy-pull-request",
      "copy-id",
      "folder",
      "pull-request",
      "save",
      "remember",
      "compact",
      "clear",
      "archive",
      "delete",
    ];
    expect(all.filter(needsPage)).toEqual(["rename", "continue", "remember", "clear"]);
  });
});
