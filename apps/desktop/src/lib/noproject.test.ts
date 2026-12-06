import { describe, expect, it } from "vitest";

import { groupThreads } from "./library";
import { draftFolder, isOwnFolder, type FolderStart } from "./noproject";
import type { ThreadSnapshot } from "./types";

const FRESH: FolderStart = { recent: [], threads: 0, can: true };
const USED: FolderStart = { recent: ["C:\\work\\shop"], threads: 3, can: true };

describe("where the next thread works", () => {
  it("tells a folder, no project and nothing chosen apart", () => {
    expect(draftFolder({ project: "C:\\work\\shop" }, USED)).toEqual({ kind: "folder", path: "C:\\work\\shop" });
    expect(draftFolder({ project: null, noProject: true }, USED)).toEqual({ kind: "none" });
    expect(draftFolder({ project: null }, USED)).toEqual({ kind: "unchosen" });
    expect(draftFolder({ project: null, noProject: false }, USED)).toEqual({ kind: "unchosen" });
  });

  it("starts with no project on a computer with no folder remembered and no thread", () => {
    expect(draftFolder({ project: null }, FRESH)).toEqual({ kind: "none" });
    // A folder used before, or a thread there, and the choice is the user's.
    expect(draftFolder({ project: null }, { ...FRESH, recent: ["C:\\work\\shop"] })).toEqual({ kind: "unchosen" });
    expect(draftFolder({ project: null }, { ...FRESH, threads: 1 })).toEqual({ kind: "unchosen" });
    // A folder remembered wins.
    expect(draftFolder({ project: "C:\\work\\shop" }, FRESH)).toEqual({ kind: "folder", path: "C:\\work\\shop" });
  });

  it("never offers no project where the engine cannot do it", () => {
    expect(draftFolder({ project: null }, { ...FRESH, can: false })).toEqual({ kind: "unchosen" });
    expect(draftFolder({ project: null, noProject: true }, { ...USED, can: false })).toEqual({ kind: "unchosen" });
  });

  it("takes an empty folder written down by an older window for none", () => {
    expect(draftFolder({ project: "" }, USED)).toEqual({ kind: "unchosen" });
    expect(draftFolder({ project: "" }, FRESH)).toEqual({ kind: "none" });
  });
});

describe("a thread's folder of its own", () => {
  it("is told by its place: chats, then the thread's id", () => {
    expect(isOwnFolder("C:\\Users\\sam\\.octet\\chats\\t10", "t10")).toBe(true);
    expect(isOwnFolder("/home/sam/.octet/chats/s1/", "s1")).toBe(true);
    expect(isOwnFolder("C:\\Users\\sam\\.octet\\chats\\t10", "t11")).toBe(false);
    expect(isOwnFolder("C:\\Users\\sam\\Projects\\t10", "t10")).toBe(false);
    expect(isOwnFolder("t10", "t10")).toBe(false);
  });
});

function snapshot(id: string, project: string, minutes: number, more: Partial<ThreadSnapshot["meta"]> = {}): ThreadSnapshot {
  const at = new Date(Date.UTC(2026, 10, 20, 12, minutes)).toISOString();
  return {
    meta: {
      id,
      title: id,
      project_dir: project,
      target: { provider: "claude", model: "opus" },
      account: null,
      permission: "ask",
      status: "idle",
      archived: false,
      parent: null,
      profile: null,
      agent: null,
      read_only: false,
      created_at: at,
      updated_at: at,
      ...more,
    },
    queue: [],
    usage: null,
  };
}

describe("the thread list", () => {
  it("lists the threads without a project under one heading, after the folders", () => {
    const threads = Object.fromEntries(
      [
        snapshot("a", "C:\\work\\shop", 1),
        snapshot("chat1", "C:\\o\\chats\\chat1", 30, { no_project: true }),
        snapshot("chat2", "C:\\o\\chats\\chat2", 20, { no_project: true }),
        snapshot("b", "C:\\work\\api", 10),
      ].map((thread) => [thread.meta.id, thread]),
    );
    const { groups } = groupThreads(threads);
    expect(groups.map((group) => (group.noProject === true ? "No project" : group.project))).toEqual([
      "C:\\work\\api",
      "C:\\work\\shop",
      "No project",
    ]);
    expect(groups[2]!.rows.map((row) => row.thread.meta.id)).toEqual(["chat1", "chat2"]);
    expect(groups[2]!.project).toBe("");
  });
});
