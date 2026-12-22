import { describe, expect, it } from "vitest";

import { nextThreadAfterSend, pruneVisits, recentList, recordVisit, stepRecent } from "./recentthreads";
import { EMPTY, type Transcript } from "./transcript";
import type { ThreadSnapshot } from "./types";

function thread(
  id: string,
  extra: Partial<ThreadSnapshot["meta"]> = {},
): ThreadSnapshot {
  return {
    meta: {
      id,
      title: `Thread ${id}`,
      project_dir: "/work/app",
      target: { provider: "claude", model: "sonnet" },
      account: null,
      permission: "ask",
      profile: null,
      status: "idle",
      parent: null,
      agent: null,
      read_only: false,
      archived: false,
      created_at: "2026-12-15T10:00:00Z",
      updated_at: "2026-12-15T10:00:00Z",
      ...extra,
    },
    queue: [],
    usage: null,
  };
}

describe("recent thread MRU helpers", () => {
  it("records visits newest-first without duplicates and caps length", () => {
    let list: string[] = [];
    list = recordVisit(list, "a");
    list = recordVisit(list, "b");
    list = recordVisit(list, "c");
    list = recordVisit(list, "a");
    expect(list).toEqual(["a", "c", "b"]);

    for (let i = 0; i < 40; i++) list = recordVisit(list, `t-${i}`);
    expect(list.length).toBeLessThanOrEqual(30);
    expect(list[0]).toBe("t-39");
  });

  it("prunes removed or archived ids while keeping order", () => {
    expect(pruneVisits(["a", "b", "c", "d"], new Set(["b", "d"]))).toEqual(["b", "d"]);
  });

  it("steps forward and backward through recent threads wrapping around", () => {
    expect(stepRecent([], null, 1)).toBeNull();
    expect(stepRecent(["a"], "a", 1)).toBeNull();
    expect(stepRecent(["a", "b", "c"], "a", 1)).toBe("b");
    expect(stepRecent(["a", "b", "c"], "b", 1)).toBe("c");
    expect(stepRecent(["a", "b", "c"], "c", 1)).toBe("a");
    expect(stepRecent(["a", "b", "c"], "a", -1)).toBe("c");
    expect(stepRecent(["a", "b", "c"], "z", 1)).toBe("a");
    expect(stepRecent(["a", "b", "c"], "z", -1)).toBe("c");
  });

  it("builds recentList with MRU first then remaining active top-level threads by updated_at", () => {
    const threads: Record<string, ThreadSnapshot> = {
      a: thread("a", { updated_at: "2026-12-15T10:00:00Z" }),
      b: thread("b", { updated_at: "2026-12-15T12:00:00Z" }),
      c: thread("c", { updated_at: "2026-12-15T11:00:00Z" }),
      arch: thread("arch", { archived: true, updated_at: "2026-12-15T15:00:00Z" }),
      sub: thread("sub", { parent: "a", updated_at: "2026-12-15T16:00:00Z" }),
    };
    const ordered = recentList(["a", "arch", "missing"], threads, "a");
    expect(ordered.map((t) => t.meta.id)).toEqual(["a", "b", "c"]);
  });
});

describe("nextThreadAfterSend", () => {
  it("prefers non-archived top-level threads needing attention (approval, question, unread), newest first", () => {
    const askingTranscript: Transcript = {
      ...EMPTY,
      asking: [{ id: "q1", questions: [] }],
    };
    const state = {
      threads: {
        cur: thread("cur", { status: "waiting_approval", updated_at: "2026-12-15T15:00:00Z" }),
        idleNew: thread("idleNew", { updated_at: "2026-12-15T14:00:00Z" }),
        unreadOld: thread("unreadOld", { updated_at: "2026-12-15T11:00:00Z" }),
        askNewer: thread("askNewer", { updated_at: "2026-12-15T12:00:00Z" }),
        archivedApproval: thread("archivedApproval", {
          status: "waiting_approval",
          archived: true,
          updated_at: "2026-12-15T16:00:00Z",
        }),
        childUnread: thread("childUnread", { parent: "cur", updated_at: "2026-12-15T17:00:00Z" }),
      },
      unread: { unreadOld: true as const, childUnread: true as const },
      transcripts: { askNewer: askingTranscript },
    };
    expect(nextThreadAfterSend(state, "cur")).toBe("askNewer");
  });

  it("falls back to most recently updated non-archived top-level thread when none need attention", () => {
    const state = {
      threads: {
        cur: thread("cur", { updated_at: "2026-12-15T15:00:00Z" }),
        older: thread("older", { updated_at: "2026-12-15T10:00:00Z" }),
        newer: thread("newer", { updated_at: "2026-12-15T13:00:00Z" }),
      },
      unread: {},
      transcripts: {},
    };
    expect(nextThreadAfterSend(state, "cur")).toBe("newer");
  });

  it("returns null when no other eligible thread exists", () => {
    const state = {
      threads: {
        cur: thread("cur"),
        arch: thread("arch", { archived: true }),
      },
      unread: {},
      transcripts: {},
    };
    expect(nextThreadAfterSend(state, "cur")).toBeNull();
  });
});
