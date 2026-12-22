// A thread's details card, from the stand-in engine's threads: which rows it
// has and what they say (the computer, where it works, its branch and pull
// request, what it changed, the threads it started, the notes about it),
// whether it stands beside the conversation or over it, kept per window,
// and whether its notes have been seen.

import { beforeEach, describe, expect, it, vi } from "vitest";

import type { DetailRow } from "./details";

type Store = typeof import("./store");
type Details = typeof import("./details");

const tick = (ms = 0) => new Promise<void>((resolve) => setTimeout(resolve, ms));

async function until(what: () => boolean, why: string): Promise<void> {
  for (let waited = 0; waited < 5000; waited += 20) {
    if (what()) return;
    await tick(20);
  }
  throw new Error(`Waited in vain: ${why}`);
}

let kept: Map<string, string>;

async function open(): Promise<{ store: Store; details: Details }> {
  vi.resetModules();
  await import("./mock");
  const store = await import("./store");
  const details = await import("./details");
  await store.start();
  await until(() => store.getState().phase === "ready" && "t1" in store.getState().threads, "the page never was ready");
  return { store, details };
}

const kinds = (rows: DetailRow[]) => rows.map((row) => row.kind);
const rowOf = <K extends DetailRow["kind"]>(rows: DetailRow[], kind: K) =>
  rows.find((row): row is Extract<DetailRow, { kind: K }> => row.kind === kind);

beforeEach(() => {
  kept = new Map();
  vi.stubGlobal("location", { search: "" });
  vi.stubGlobal("window", {});
  vi.stubGlobal("document", { hidden: true });
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => kept.get(key) ?? null,
    setItem: (key: string, value: string) => void kept.set(key, value),
    removeItem: (key: string) => void kept.delete(key),
  });
});

describe("a thread's details card", () => {
  it("says the computer, where it works, its branch, pull request, changes and sub-agents", async () => {
    const { store, details } = await open();
    await until(() => store.getState().threadGit.t1 !== undefined, "the branch of t1 was never heard");
    const rows = details.detailRows(store.getState(), "t1");
    expect(kinds(rows)).toEqual(["computer", "works_in", "line", "branch", "git", "pull_request", "changes", "line", "sub_agents"]);
    expect(rowOf(rows, "computer")).toMatchObject({ name: store.hereName(store.getState()), title: "This thread runs on this PC." });
    // (t1 was started to work in the project folder itself.)
    expect(store.getState().threads.t1!.meta.isolation).toBe("folder");
    expect(rowOf(rows, "works_in")!.words).toBe(details.THE_PROJECT_FOLDER);
    expect(rowOf(rows, "branch")).toMatchObject({ branch: "fix/checkout-rounding", folder: null });
    expect(rowOf(rows, "pull_request")!.pr).toMatchObject({ number: 142, state: "open" });
    // What it changed is not known until the Changes pane has heard it.
    expect(rowOf(rows, "changes")).toEqual({ kind: "changes", files: null, added: 0, removed: 0 });
    const sub = rowOf(rows, "sub_agents")!;
    expect(sub.threads.map((child) => child.id)).toEqual(["t2"]);
    expect(sub.threads[0]!.title).toBe(store.getState().threads.t2!.meta.agent ?? store.getState().threads.t2!.meta.title);
    expect(details.subAgentsLine(sub.working)).toBe(sub.working > 0 ? `Sub-agents · ${sub.working} working` : "Sub-agents");
  });

  it("counts what it changed once that is known", async () => {
    const { store, details } = await open();
    const rows = details.detailRows(store.getState(), "t1", { files: 3, added: 40, removed: 2 });
    expect(rowOf(rows, "changes")).toEqual({ kind: "changes", files: 3, added: 40, removed: 2 });
  });

  it("says its own copy and a merged pull request", async () => {
    const { store, details } = await open();
    await until(() => store.getState().threadGit.t4 !== undefined, "the branch of t4 was never heard");
    const rows = details.detailRows(store.getState(), "t4");
    expect(rowOf(rows, "works_in")!.words).toBe(details.ITS_OWN_COPY);
    expect(rowOf(rows, "branch")!.branch).toBe("octet/why-are-invoices-sent-twice-7be21f04");
    expect(rowOf(rows, "pull_request")!.pr).toMatchObject({ number: 57, state: "merged" });
    // No sub-agents, no notes: no line at the end.
    expect(rows[rows.length - 1]!.kind).toBe("changes");
  });

  it("leaves out where a thread without a project works, and shows its notes once read", async () => {
    const { store, details } = await open();
    let rows = details.detailRows(store.getState(), "t10");
    expect(kinds(rows)).not.toContain("works_in");
    expect(rowOf(rows, "computer")!.folderTitle).toMatch(/folder/i);
    store.selectThread("t10");
    await until(() => details.detailRows(store.getState(), "t10").some((row) => row.kind === "about"), "the notes never came");
    rows = details.detailRows(store.getState(), "t10");
    const about = rowOf(rows, "about")!;
    expect(about.notes.length).toBeGreaterThan(0);
    // The line before the notes, none after them.
    expect(rows[rows.length - 1]!.kind).toBe("about");
    expect(rows[rows.length - 2]!.kind).toBe("line");
  });

  it("never starts or ends with a line, nor has two in a row", async () => {
    const { store, details } = await open();
    for (const id of Object.keys(store.getState().threads)) {
      const rows = details.detailRows(store.getState(), id);
      expect(rows[0]?.kind, id).toBe("computer");
      expect(rows[rows.length - 1]?.kind, id).not.toBe("line");
      rows.forEach((row, index) => {
        if (row.kind === "line") expect(rows[index + 1]?.kind, id).not.toBe("line");
      });
    }
    expect(details.detailRows(store.getState(), "nobody")).toEqual([]);
  });

  it("offers no commit without a branch", async () => {
    const { store, details } = await open();
    const rows = details.detailRows(store.getState(), "t10");
    expect(kinds(rows)).not.toContain("git");
    expect(kinds(rows)).not.toContain("branch");
  });
});

describe("where the card stands", () => {
  it("beside the conversation where there is room, over it elsewhere and on a phone", async () => {
    const { details } = await open();
    expect(details.docks(details.DOCK_AT, false)).toBe(true);
    expect(details.docks(details.DOCK_AT - 1, false)).toBe(false);
    expect(details.docks(1600, true)).toBe(false);
  });

  it("is open beside the conversation unless closed, and that is kept for the window", async () => {
    const { details } = await open();
    expect(details.detailsOpen.get()).toBe(true);
    details.keepDetails(false);
    expect(details.detailsOpen.get()).toBe(false);
    expect(kept.get("octet.details")).toBe("closed");
    details.keepDetails(true);
    expect(details.detailsOpen.get()).toBe(true);
  });
});

/** The card of a thread, open beside the conversation, as its first paint. */
async function drawCard(store: Store, thread: string): Promise<string> {
  const React = await import("react");
  const { renderToString } = await import("react-dom/server");
  const { DetailsCard } = await import("../components/DetailsCard");
  const html = renderToString(
    React.createElement(DetailsCard, {
      thread: store.getState().threads[thread]!,
      open: true,
      mode: "beside",
      changes: { files: null, added: 0, removed: 0 },
      diff: null,
      problem: null,
      onOpenChanges: () => undefined,
      onClose: () => undefined,
    }),
  );
  return html.replace(/<!-- -->/g, "").replace(/&#x27;/g, "'");
}

describe("About this thread", () => {
  it("is one folded row, with the number of notes, only where there are notes", async () => {
    const { store, details } = await open();
    store.selectThread("t10");
    await until(() => details.detailRows(store.getState(), "t10").some((row) => row.kind === "about"), "the notes never came");
    const notes = rowOf(details.detailRows(store.getState(), "t10"), "about")!.notes;
    const html = await drawCard(store, "t10");
    // The row: its words, its number, folded.
    const row = html.match(/<button[^>]*aria-expanded="(true|false)"[^>]*>(?:(?!<\/button>).)*About this thread(?:(?!<\/button>).)*<\/button>/s);
    expect(row, "no row for the notes").not.toBeNull();
    expect(row![1]).toBe("false");
    expect(row![0]).toContain(`aria-label="${details.notesCount(notes.length)}"`);
    expect(row![0]).toContain(`>${notes.length}<`);
    // The notes themselves are not in sight until it is unfolded.
    for (const note of notes) expect(html).not.toContain(note.slice(0, 40));
    // A thread without notes has no such row.
    expect(await drawCard(store, "t1")).not.toContain(details.ABOUT_THIS_THREAD);
  });

  it("unfolds and folds again on a click", async () => {
    const { details } = await open();
    let unfolded = false;
    unfolded = details.toggleAbout("t10", 2, unfolded);
    expect(unfolded).toBe(true);
    unfolded = details.toggleAbout("t10", 2, unfolded);
    expect(unfolded).toBe(false);
  });

  it("says a thread's notes are unseen (the dot) until they were unfolded once, and again when one more comes", async () => {
    const { details } = await open();
    let heard = 0;
    const stop = details.notesSeen.subscribe(() => heard++);
    expect(details.notesUnseen("t10", 0)).toBe(false);
    expect(details.notesUnseen("t10", 2)).toBe(true);
    // Folding (a click on unfolded notes) is not seeing them.
    details.toggleAbout("t10", 2, true);
    expect(details.notesUnseen("t10", 2)).toBe(true);
    expect(heard).toBe(0);
    // Unfolding is.
    details.toggleAbout("t10", 2, false);
    expect(details.notesUnseen("t10", 2)).toBe(false);
    expect(heard).toBe(1);
    // A note more, and the dot is back until it is unfolded again.
    expect(details.notesUnseen("t10", 3)).toBe(true);
    details.toggleAbout("t10", 3, false);
    expect(details.notesUnseen("t10", 3)).toBe(false);
    // (Each thread on its own.)
    expect(details.notesUnseen("t1", 1)).toBe(true);
    stop();
  });
});

describe("sub-agents in the details card", () => {
  it("marks running, approval-waiting and retry-waiting sub-agents active and idle/error ones finished", async () => {
    const { store, details } = await open();
    const base = store.getState();
    const parent = base.threads.t1!;
    const makeChild = (
      id: string,
      status: "running" | "waiting_approval" | "idle" | "error",
      createdAt: string,
      waiting?: { reason: "limit"; until: string; since: string; attempt: number; message: string },
    ) => ({
      ...parent,
      meta: {
        ...parent.meta,
        id,
        title: id,
        agent: id,
        parent: "t1",
        status,
        waiting,
        created_at: createdAt,
        updated_at: createdAt,
      },
    });
    const state = {
      ...base,
      threads: {
        t1: parent,
        "sub-running": makeChild("sub-running", "running", "2026-01-10T12:01:00.000Z"),
        "sub-approval": makeChild("sub-approval", "waiting_approval", "2026-01-10T12:02:00.000Z"),
        "sub-waiting": makeChild("sub-waiting", "error", "2026-01-10T12:03:00.000Z", {
          reason: "limit",
          until: "2026-01-10T12:30:00.000Z",
          since: "2026-01-10T12:03:00.000Z",
          attempt: 1,
          message: "Waiting for limit reset.",
        }),
        "sub-idle": makeChild("sub-idle", "idle", "2026-01-10T12:04:00.000Z"),
        "sub-error": makeChild("sub-error", "error", "2026-01-10T12:05:00.000Z"),
      },
    };

    const rows = details.detailRows(state, "t1");
    const sub = rowOf(rows, "sub_agents")!;
    expect(sub.threads.map((child) => [child.id, child.active])).toEqual([
      ["sub-running", true],
      ["sub-approval", true],
      ["sub-waiting", true],
      ["sub-idle", false],
      ["sub-error", false],
    ]);

    const { active, finished } = details.splitSubAgents(sub.threads);
    expect(active.map((child) => child.id)).toEqual(["sub-running", "sub-approval", "sub-waiting"]);
    expect(finished.map((child) => child.id)).toEqual(["sub-idle", "sub-error"]);
    expect(details.finishedSubAgentsCount(1)).toBe("1 finished sub-agent");
    expect(details.finishedSubAgentsCount(2)).toBe("2 finished sub-agents");
  });

  it("shows active sub-agents directly and folds finished ones behind a closed toggle by default", async () => {
    const { details } = await open();
    const React = await import("react");
    const { renderToString } = await import("react-dom/server");
    const { SubAgents } = await import("../components/DetailsCard");

    const updated = new Date().toISOString();
    const activeChild = {
      id: "sub-active",
      title: "active-researcher",
      state: { mark: "running" as const, words: "Working" },
      status: "Working",
      updated,
      active: true,
    };
    const finishedOne = {
      id: "sub-done-1",
      title: "finished-reviewer",
      state: { mark: "unread" as const, words: "Done" },
      status: "Ready",
      updated,
      active: false,
    };
    const finishedTwo = {
      id: "sub-done-2",
      title: "finished-tester",
      state: { mark: "failed" as const, words: "Failed" },
      status: "Error",
      updated,
      active: false,
    };

    const mixedHtml = renderToString(
      React.createElement(SubAgents, {
        thread: "t1",
        working: 1,
        threads: [activeChild, finishedOne, finishedTwo],
      }),
    ).replace(/<!-- -->/g, "");

    expect(mixedHtml).toContain("active-researcher");
    expect(mixedHtml).not.toContain("finished-reviewer");
    expect(mixedHtml).not.toContain("finished-tester");

    const toggle = mixedHtml.match(/<button[^>]*details-sub-toggle[^>]*>(?:(?!<\/button>).)*<\/button>/s);
    expect(toggle, "missing Finished toggle button").not.toBeNull();
    expect(toggle![0]).toContain('aria-expanded="false"');
    expect(toggle![0]).toContain(details.FINISHED_SUB_AGENTS);
    expect(toggle![0]).toContain('aria-label="2 finished sub-agents"');
    expect(toggle![0]).toContain(">2<");

    const activeOnlyHtml = renderToString(
      React.createElement(SubAgents, {
        thread: "t1",
        working: 1,
        threads: [activeChild],
      }),
    ).replace(/<!-- -->/g, "");

    expect(activeOnlyHtml).toContain("active-researcher");
    expect(activeOnlyHtml).not.toContain("details-sub-toggle");
    expect(activeOnlyHtml).not.toContain(details.FINISHED_SUB_AGENTS);
  });

  it("includes the AI's own task list row when a TodoWrite tool call is in the transcript", async () => {
    const { store, details } = await open();
    const { applyEvents, EMPTY } = await import("./transcript");
    const transcript = applyEvents(EMPTY, [
      {
        seq: 1,
        ts: "2026-12-15T10:00:00Z",
        kind: {
          type: "tool_call",
          id: "tc-1",
          name: "TodoWrite",
          input: {
            todos: [
              { content: "Inspect code", status: "completed" },
              { content: "Write tests", status: "in_progress" },
              { content: "Run build", status: "pending" },
            ],
          },
        },
      },
    ]);
    const state = {
      ...store.getState(),
      transcripts: { ...store.getState().transcripts, t1: transcript },
    };
    const rows = details.detailRows(state, "t1");
    expect(rowOf(rows, "tasks")).toEqual({
      kind: "tasks",
      done: 1,
      items: [
        { label: "Inspect code", status: "completed" },
        { label: "Write tests", status: "in_progress" },
        { label: "Run build", status: "pending" },
      ],
    });
  });
});
