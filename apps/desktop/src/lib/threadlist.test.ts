import { describe, expect, it } from "vitest";

import { clockWords, rowMark, rowWords } from "./carryon";
import { groupThreads } from "./library";
import {
  arrangeKept,
  cardState,
  helperRollup,
  hideList,
  hueOf,
  isListKey,
  keepArrange,
  latestFirst,
  listHidden,
  MARK_HUES,
  projectMark,
  providerWord,
  type HelperRollup,
} from "./threadlist";
import { shouldMarkUnreadOnThreadUpdate } from "./store";
import type { ThreadSnapshot, Waiting } from "./types";

const NOON = Date.UTC(2026, 0, 10, 12, 0);

function thread(
  id: string,
  project: string,
  changedMinutesAgo: number,
  more: Partial<ThreadSnapshot["meta"]> = {},
): ThreadSnapshot {
  const when = new Date(NOON - changedMinutesAgo * 60_000).toISOString();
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
      created_at: when,
      updated_at: when,
      ...more,
    },
    queue: [],
    usage: null,
  };
}

const byId = (list: ThreadSnapshot[]) => Object.fromEntries(list.map((entry) => [entry.meta.id, entry]));
const order = (rows: { thread: ThreadSnapshot; depth: number }[]) => rows.map((row) => `${row.thread.meta.id}:${row.depth}`);

describe("a project's mark", () => {
  it("is the first two letters of the folder's name, in capitals", () => {
    expect(projectMark("billing-api").letters).toBe("BI");
    expect(projectMark("shop").letters).toBe("SH");
    expect(projectMark("notes").letters).toBe("NO");
    // Signs and spaces are passed over; digits and letters of any language count.
    expect(projectMark(".dotfiles").letters).toBe("DO");
    expect(projectMark("_ 3d-print").letters).toBe("3D");
    expect(projectMark("über").letters).toBe("ÜB");
    expect(projectMark("x").letters).toBe("X");
    expect(projectMark("--").letters).toBe("?");
  });

  it("has one of the eight colours, picked from the name, always the same one for the same folder", () => {
    for (const name of ["billing-api", "shop", "notes", "harbor", "dotfiles", "a", ""]) {
      const hue = projectMark(name).hue;
      expect(hue).toBeGreaterThanOrEqual(1);
      expect(hue).toBeLessThanOrEqual(MARK_HUES);
      expect(projectMark(name).hue).toBe(hue);
      expect(hueOf(name)).toBe(hue);
    }
    // Windows writes the same folder with either case.
    expect(hueOf("Billing-API")).toBe(hueOf("billing-api"));
    // Fixed by the name alone: these do not change from one run (or build) to the next.
    expect(["billing-api", "shop", "notes", "harbor", "api"].map(hueOf)).toEqual([2, 2, 3, 4, 8]);
  });

  it("spreads many names over all eight colours", () => {
    const seen = new Set<number>();
    for (let index = 0; index < 200; index++) seen.add(hueOf(`project-${index}`));
    expect([...seen].sort()).toEqual([1, 2, 3, 4, 5, 6, 7, 8]);
  });
});

describe("the state a card says", () => {
  const now = NOON;
  it("is the row's mark in a word or two, or nothing (and the time is shown)", () => {
    expect(cardState("running", null, now)).toEqual({ mark: "running", words: "Working" });
    expect(cardState("running", null, now, null, true)).toEqual({ mark: "running", words: "Compacting" });
    expect(cardState("asks", null, now)).toEqual({ mark: "asks", words: "Approval" });
    expect(cardState("failed", null, now)).toEqual({ mark: "failed", words: "Failed" });
    expect(cardState("unread", null, now)).toEqual({ mark: "unread", words: "Done" });
    expect(cardState(null, null, now)).toBeNull();
  });

  it("says when a waiting thread carries on, at the time the list's words give", () => {
    const until = new Date(now + 25 * 60_000).toISOString();
    const state = cardState("waiting", { until }, now);
    expect(state).toEqual({ mark: "waiting", words: `Waiting · ${clockWords(until, now)}` });
    expect(rowWords({ until }, now)).toBe(`waiting until ${clockWords(until, now)}`);
    expect(cardState("waiting", { until: null }, now)).toEqual({ mark: "waiting", words: "Waiting" });
    expect(cardState("waiting", { until: "not a time" }, now)?.words).toBe("Waiting");
  });

  it("follows the order of the row's marks: a waiting thread is never shown as failed, finished only when not looked at", () => {
    const waiting: Waiting = {
      reason: "limit",
      until: new Date(now + 60_000).toISOString(),
      since: new Date(now).toISOString(),
      attempt: 1,
      message: "The account's limit was reached.",
    };
    expect(cardState(rowMark({ status: "error" }, waiting, true), waiting, now)?.mark).toBe("waiting");
    expect(cardState(rowMark({ status: "error" }, null, true), null, now)?.words).toBe("Failed");
    expect(cardState(rowMark({ status: "idle" }, null, true), null, now)?.words).toBe("Done");
    expect(cardState(rowMark({ status: "idle" }, null, false), null, now)).toBeNull();
    expect(cardState(rowMark({ status: "waiting_approval" }, null, true), null, now)?.words).toBe("Approval");
    expect(cardState(rowMark({ status: "running" }, null, true), null, now)?.words).toBe("Working");
  });

  it("never labels an interrupted (stopped) thread as Done", () => {
    expect(cardState(rowMark({ status: "idle" }, null, false), null, now, "interrupted")).toBeNull();
    expect(cardState("unread", null, now, "interrupted")).toEqual({ mark: "unread", words: "Stopped" });
    expect(cardState("unread", null, now, "completed")).toEqual({ mark: "unread", words: "Done" });

    const running = thread("t-stop", "C:\\shop", 1, { status: "running" });
    const stopped = thread("t-stop", "C:\\shop", 0, { status: "idle", last_stop: "interrupted" });
    const completed = thread("t-stop", "C:\\shop", 0, { status: "idle", last_stop: "completed" });
    expect(shouldMarkUnreadOnThreadUpdate(running, stopped, false)).toBe(false);
    expect(shouldMarkUnreadOnThreadUpdate(running, completed, false)).toBe(true);
  });
});

describe("the provider on a card", () => {
  it("is a short quiet word", () => {
    expect(providerWord("claude", "Claude Code")).toBe("Claude");
    expect(providerWord("codex")).toBe("Codex");
    expect(providerWord("antigravity", "Antigravity")).toBe("Antigravity");
    expect(providerWord("copilot", "GitHub Copilot")).toBe("Copilot");
    expect(providerWord("gemini", "Google Gemini")).toBe("Gemini");
  });

  it("is the engine's name for one it does not know, else the provider as it is called", () => {
    expect(providerWord("newcomer", "Newcomer AI")).toBe("Newcomer AI");
    expect(providerWord("newcomer", "  ")).toBe("newcomer");
    expect(providerWord("newcomer")).toBe("newcomer");
  });
});

describe("latest first", () => {
  it("puts the thread that changed last on top, whenever it was started", () => {
    const rows = latestFirst(
      byId([
        thread("old-but-busy", "C:\\shop", 1, { created_at: new Date(NOON - 9_000 * 60_000).toISOString() }),
        thread("new-and-quiet", "C:\\api", 30),
        thread("middle", "C:\\shop", 10),
      ]),
    );
    expect(order(rows)).toEqual(["old-but-busy:0", "middle:0", "new-and-quiet:0"]);
  });

  it("puts the pinned ones on top, latest first among them too", () => {
    const rows = latestFirst(
      byId([
        thread("a", "C:\\shop", 1),
        thread("pinned-old", "C:\\api", 500, { pinned: true }),
        thread("pinned-new", "C:\\notes", 50, { pinned: true }),
        thread("b", "C:\\shop", 5),
      ]),
    );
    expect(order(rows)).toEqual(["pinned-new:0", "pinned-old:0", "a:0", "b:0"]);
  });

  it("excludes sub-agents (direct children and grandchildren) from the sidebar list", () => {
    const parentAt = new Date(NOON - 100 * 60_000).toISOString();
    const rows = latestFirst(
      byId([
        thread("parent", "C:\\shop", 60, { created_at: parentAt }),
        thread("other", "C:\\api", 20),
        thread("helper-2", "C:\\shop", 0, { parent: "parent", agent: "reviewer", created_at: new Date(NOON - 50 * 60_000).toISOString() }),
        thread("helper-1", "C:\\shop", 70, { parent: "parent", agent: "explorer", created_at: new Date(NOON - 90 * 60_000).toISOString() }),
        thread("grandchild", "C:\\shop", 75, { parent: "helper-1", created_at: new Date(NOON - 80 * 60_000).toISOString() }),
      ]),
    );
    expect(order(rows)).toEqual(["other:0", "parent:0"]);
  });

  it("excludes orphaned sub-agents even when their parent is missing or they are marked pinned", () => {
    const rows = latestFirst(
      byId([thread("orphan", "C:\\shop", 5, { parent: "gone", pinned: true }), thread("pinned", "C:\\shop", 50, { pinned: true })]),
    );
    expect(order(rows)).toEqual(["pinned:0"]);
  });

  it("lists every top-level thread exactly once, in projects and without, excluding sub-agents", () => {
    const list = [
      thread("p", "C:\\shop", 3, { pinned: true }),
      thread("n", "C:\\Users\\sam\\.octet\\chats\\n", 1, { no_project: true }),
      thread("s", "C:\\shop", 2, { parent: "p" }),
      thread("q", "C:\\api", 4),
    ];
    const rows = latestFirst(byId(list));
    expect(rows.map((row) => row.thread.meta.id).sort()).toEqual(["n", "p", "q"]);
    expect(order(rows)).toEqual(["p:0", "n:0", "q:0"]);
  });
});

describe("by project", () => {
  it("groups the same threads under their folders, the threads without a project last, the pinned apart", () => {
    const list = [
      thread("shop-1", "C:\\shop", 3),
      thread("api-1", "C:\\api", 1),
      thread("chat", "C:\\Users\\sam\\.octet\\chats\\chat", 0, { no_project: true }),
      thread("shop-2", "C:\\Shop", 10),
      thread("pinned", "C:\\api", 40, { pinned: true }),
    ];
    const { pinned, groups } = groupThreads(byId(list));
    expect(pinned.map((row) => row.thread.meta.id)).toEqual(["pinned"]);
    expect(groups.map((group) => (group.noProject ? "(none)" : group.project))).toEqual(["C:\\api", "C:\\shop", "(none)"]);
    // A folder written with another case is the same folder.
    expect(groups[1]!.rows.map((row) => row.thread.meta.id)).toEqual(["shop-1", "shop-2"]);
    // Every thread is somewhere, once.
    const all = [...pinned, ...groups.flatMap((group) => group.rows)].map((row) => row.thread.meta.id).sort();
    expect(all).toEqual(list.map((entry) => entry.meta.id).sort());
  });
});

describe("what the list remembers", () => {
  it("is arranged latest first until another way is chosen", () => {
    expect(arrangeKept()).toBe("latest");
    // (Where nothing can be kept, the choice still holds while the window is open: no error.)
    expect(() => keepArrange("project")).not.toThrow();
  });

  it("is hidden and shown again, and says so to whoever listens", () => {
    let heard = 0;
    const stop = listHidden.subscribe(() => (heard += 1));
    const before = listHidden.get();
    hideList(true);
    expect(listHidden.get()).toBe(true);
    hideList(false);
    expect(listHidden.get()).toBe(false);
    expect(heard).toBe(2);
    stop();
    hideList(before);
  });

  it("hides and shows the list with Ctrl+B, and with no other key", () => {
    const key = (more: Partial<Parameters<typeof isListKey>[0]>) =>
      isListKey({ key: "b", ctrlKey: false, metaKey: false, altKey: false, shiftKey: false, ...more });
    expect(key({ ctrlKey: true })).toBe(true);
    expect(key({ key: "B", ctrlKey: true })).toBe(true);
    expect(key({ metaKey: true })).toBe(true);
    expect(key({})).toBe(false);
    expect(key({ ctrlKey: true, shiftKey: true })).toBe(false);
    expect(key({ ctrlKey: true, altKey: true })).toBe(false);
    expect(key({ key: "n", ctrlKey: true })).toBe(false);
  });
});

describe("helper rollup", () => {
  it("counts direct children and grandchildren by state and skips archived and unrelated threads", () => {
    const map = byId([
      thread("p", "C:\\shop", 10),
      thread("other", "C:\\shop", 10),
      thread("c-run", "C:\\shop", 1, { parent: "p", status: "running" }),
      thread("c-ask", "C:\\shop", 2, { parent: "p", status: "waiting_approval" }),
      thread("c-input", "C:\\shop", 3, { parent: "p", status: "waiting_approval", asks_question: true }),
      thread("c-err", "C:\\shop", 4, { parent: "p", status: "error" }),
      thread("c-done", "C:\\shop", 5, { parent: "p", status: "idle" }),
      thread("c-arch", "C:\\shop", 6, { parent: "p", status: "running", archived: true }),
      thread("gc-run", "C:\\shop", 0, { parent: "c-done", status: "running" }),
      thread("other-child", "C:\\shop", 1, { parent: "other", status: "running" }),
      thread("side", "C:\\shop", 1, { parent: null, side_of: "p", status: "running" }),
    ]);

    expect(helperRollup(map, "p")).toEqual({
      total: 6,
      running: 2,
      asks: 1,
      input: 1,
      failed: 1,
      active: 4,
    });
    expect(helperRollup(map, "other")).toEqual({
      total: 1,
      running: 1,
      asks: 0,
      input: 0,
      failed: 0,
      active: 1,
    });
    expect(helperRollup(map, "missing")).toEqual({
      total: 0,
      running: 0,
      asks: 0,
      input: 0,
      failed: 0,
      active: 0,
    });
  });

  it("guards against parent cycles and enforces the 16-level depth cap", () => {
    const list: ThreadSnapshot[] = [
      thread("root", "C:\\shop", 20),
      // Cycle disconnected from root
      thread("cyc-a", "C:\\shop", 1, { parent: "cyc-b", status: "running" }),
      thread("cyc-b", "C:\\shop", 1, { parent: "cyc-a", status: "running" }),
      // Self cycle
      thread("self", "C:\\shop", 1, { parent: "self", status: "running" }),
    ];
    let prev = "root";
    for (let depth = 1; depth <= 18; depth++) {
      const id = `d-${depth}`;
      list.push(thread(id, "C:\\shop", 1, { parent: prev, status: "running" }));
      prev = id;
    }

    const rollup = helperRollup(byId(list), "root");
    expect(rollup.total).toBe(16);
    expect(rollup.running).toBe(16);
    expect(rollup.active).toBe(16);
  });

  it("rolls active helpers onto an idle, unread, or failed parent card without overriding parent active/waiting states", () => {
    const now = NOON;
    const oneRunning: HelperRollup = { total: 1, running: 1, asks: 0, input: 0, failed: 0, active: 1 };
    const twoRunning: HelperRollup = { total: 2, running: 2, asks: 0, input: 0, failed: 0, active: 2 };
    const withInput: HelperRollup = { total: 2, running: 1, asks: 0, input: 1, failed: 0, active: 2 };
    const withApproval: HelperRollup = { total: 3, running: 1, asks: 1, input: 1, failed: 0, active: 3 };
    const noneActive: HelperRollup = { total: 2, running: 0, asks: 0, input: 0, failed: 1, active: 0 };

    // Idle / unread / error parent surfaces active helpers (never shows "Done" while helpers work).
    expect(cardState(null, null, now, null, false, oneRunning)).toEqual({ mark: "running", words: "1 helper" });
    expect(cardState(null, null, now, null, false, twoRunning)).toEqual({ mark: "running", words: "2 helpers" });
    expect(cardState("unread", null, now, "completed", false, twoRunning)).toEqual({
      mark: "running",
      words: "2 helpers",
    });
    expect(cardState("failed", null, now, "failed", false, oneRunning)).toEqual({
      mark: "running",
      words: "1 helper",
    });
    expect(cardState(null, null, now, null, false, withInput)).toEqual({ mark: "input", words: "Input" });
    expect(cardState("unread", null, now, "completed", false, withApproval)).toEqual({
      mark: "asks",
      words: "Approval",
    });

    // Parent's own running / compacting / approval / input / waiting always wins.
    expect(cardState("running", null, now, null, false, withApproval)).toEqual({ mark: "running", words: "Working" });
    expect(cardState("running", null, now, null, true, withApproval)).toEqual({
      mark: "running",
      words: "Compacting",
    });
    expect(cardState("asks", null, now, null, false, twoRunning)).toEqual({ mark: "asks", words: "Approval" });
    expect(cardState("input", null, now, null, false, twoRunning)).toEqual({ mark: "input", words: "Input" });
    const until = new Date(now + 10 * 60_000).toISOString();
    expect(cardState("waiting", { until }, now, null, false, withApproval)).toEqual({
      mark: "waiting",
      words: `Waiting · ${clockWords(until, now)}`,
    });

    // When no helpers are active, normal parent state applies.
    expect(cardState("unread", null, now, "completed", false, noneActive)).toEqual({ mark: "unread", words: "Done" });
    expect(cardState("failed", null, now, "failed", false, noneActive)).toEqual({ mark: "failed", words: "Failed" });
    expect(cardState(null, null, now, null, false, noneActive)).toBeNull();
  });

  it("includes non-archived linked remote_helpers present in threads and skips offline, archived, and duplicates", () => {
    const map = byId([
      thread("p", "C:\\shop", 10, {
        remote_helpers: [
          {
            machine_id: "mac-1",
            machine_name: "Mac Studio",
            thread_id: "r-run",
            agent: "test-writer",
            title: "test-writer: Run iOS tests",
          },
          {
            machine_id: "mac-1",
            machine_name: "Mac Studio",
            thread_id: "r-run",
            agent: "test-writer",
            title: "duplicate should be ignored",
          },
          {
            machine_id: "linux-1",
            machine_name: "Build Box",
            thread_id: "r-ask",
            agent: "debugger",
            title: "debugger: Check CI",
          },
          {
            machine_id: "linux-1",
            machine_name: "Build Box",
            thread_id: "r-arch",
            agent: "explorer",
            title: "explorer: Archived remote",
          },
          {
            machine_id: "mac-2",
            machine_name: "MacBook",
            thread_id: "r-offline",
            agent: "reviewer",
            title: "reviewer: Offline machine",
          },
        ],
      }),
      thread("local-run", "C:\\shop", 1, { parent: "p", status: "running" }),
      // Remote threads live as top-level threads on their remote machine (parent: null)
      thread("r-run", "/Users/dev/shop", 1, { parent: null, status: "running" }),
      thread("r-ask", "/srv/shop", 2, { parent: null, status: "waiting_approval" }),
      thread("r-arch", "/srv/shop", 3, { parent: null, status: "running", archived: true }),
    ]);

    const rollup = helperRollup(map, "p");
    expect(rollup).toEqual({
      total: 3,
      running: 2,
      asks: 1,
      input: 0,
      failed: 0,
      active: 3,
    });
    // Approval from remote helper rolls onto an idle parent card.
    expect(cardState(null, null, NOON, null, false, rollup)).toEqual({ mark: "asks", words: "Approval" });
  });
});
