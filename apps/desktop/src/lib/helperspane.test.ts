import { describe, expect, it } from "vitest";

import { buildHelpersOverview } from "./helperspane";
import { applyEvents, EMPTY, type Transcript } from "./transcript";
import type { OctetEvent, ThreadSnapshot } from "./types";

const NOON = Date.UTC(2026, 11, 26, 12, 0, 0);

function makeThread(
  id: string,
  minutesAgo: number,
  more: Partial<ThreadSnapshot["meta"]> = {},
): ThreadSnapshot {
  const ts = new Date(NOON - minutesAgo * 60_000).toISOString();
  return {
    meta: {
      id,
      title: `Thread ${id}`,
      project_dir: "C:\\project",
      target: { provider: "claude", model: "claude-sonnet-4-6" },
      account: null,
      permission: "ask",
      status: "idle",
      archived: false,
      parent: null,
      profile: null,
      agent: null,
      read_only: false,
      created_at: ts,
      updated_at: ts,
      ...more,
    },
    queue: [],
    usage: null,
  };
}

function makeTranscript(events: OctetEvent[]): Transcript {
  return applyEvents(EMPTY, events);
}

const byId = (list: ThreadSnapshot[]) => Object.fromEntries(list.map((entry) => [entry.meta.id, entry]));

describe("buildHelpersOverview", () => {
  it("returns an empty overview when a thread has no sub-agents", () => {
    const overview = buildHelpersOverview(byId([makeThread("root", 5)]), {}, "root", NOON);
    expect(overview.rows).toEqual([]);
    expect(overview.counts).toEqual({ total: 0, working: 0, needsYou: 0, done: 0, failed: 0 });
    expect(overview.summaryLine).toBe("No helpers");
  });

  it("orders waiting_approval, running, error, then idle, newest updated_at first within each bucket", () => {
    const threads = byId([
      makeThread("root", 30),
      makeThread("idle-old", 20, { parent: "root", status: "idle", agent: "researcher" }),
      makeThread("idle-new", 2, { parent: "root", status: "idle", agent: "reviewer", last_stop: "interrupted" }),
      makeThread("err-old", 15, { parent: "root", status: "error", agent: "builder" }),
      makeThread("err-new", 4, { parent: "root", status: "error", agent: "tester" }),
      makeThread("run-old", 10, { parent: "root", status: "running", agent: "worker-1" }),
      makeThread("run-new", 1, { parent: "root", status: "running", agent: "worker-2" }),
      makeThread("ask-old", 8, { parent: "root", status: "waiting_approval", agent: "deployer" }),
      makeThread("ask-new", 3, {
        parent: "root",
        status: "waiting_approval",
        asks_question: true,
        agent: "planner",
      }),
      makeThread("archived", 0, { parent: "root", status: "running", archived: true }),
      makeThread("side", 0, { parent: null, side_of: "root", status: "running" }),
      makeThread("other-root", 0, { status: "running" }),
      makeThread("other-child", 0, { parent: "other-root", status: "running" }),
    ]);

    const overview = buildHelpersOverview(threads, {}, "root", NOON);
    expect(overview.rows.map((row) => row.id)).toEqual([
      "ask-new",
      "ask-old",
      "run-new",
      "run-old",
      "err-new",
      "err-old",
      "idle-new",
      "idle-old",
    ]);
    expect(overview.counts).toEqual({
      total: 8,
      working: 2,
      needsYou: 2,
      done: 2,
      failed: 2,
    });
    expect(overview.summaryLine).toBe("2 working · 2 needs you · 2 failed · 2 done");
    expect(overview.rows[0]!.asksQuestion).toBe(true);
    expect(overview.rows[1]!.asksQuestion).toBe(false);
    expect(overview.rows[6]!.lastStop).toBe("interrupted");
    expect(overview.rows[6]!.updatedAgo).toBe("2m ago");
  });

  it("includes grandchildren with depth, defaults role to sub-agent, and preserves workspace branch and readOnly", () => {
    const threads = byId([
      makeThread("root", 20),
      makeThread("child", 10, {
        parent: "root",
        status: "idle",
        agent: null,
        read_only: true,
        workspace: {
          path: "C:\\wt\\a",
          root: "C:\\wt\\a",
          branch: "octet/helper-a",
          base: "abc123",
          repo: "C:\\project",
        },
      }),
      makeThread("grandchild", 1, {
        parent: "child",
        status: "running",
        agent: "auditor",
      }),
    ]);

    const overview = buildHelpersOverview(threads, {}, "root", NOON);
    expect(overview.rows.map((r) => [r.id, r.parentId, r.depth, r.role])).toEqual([
      ["grandchild", "child", 2, "auditor"],
      ["child", "root", 1, "sub-agent"],
    ]);
    expect(overview.rows[1]!.readOnly).toBe(true);
    expect(overview.rows[1]!.branch).toBe("octet/helper-a");
    expect(overview.rows[0]!.machineName).toBeNull();
    expect(overview.summaryLine).toBe("1 working · 1 done");
  });

  it("extracts latestActivity in priority order (streaming > thinking > latest tool/assistant) and counts tool+thinking steps", () => {
    const startIso = new Date(NOON - 90_000).toISOString();
    const compactIso = new Date(NOON - 30_000).toISOString();

    const threads = byId([
      makeThread("root", 20),
      makeThread("h-stream", 1, { parent: "root", status: "running", agent: "writer" }),
      makeThread("h-think", 2, { parent: "root", status: "running", agent: "thinker" }),
      makeThread("h-tool", 3, { parent: "root", status: "running", agent: "runner" }),
      makeThread("h-compact", 4, {
        parent: "root",
        status: "running",
        agent: "compactor",
        compacting_since: compactIso,
      }),
      makeThread("h-done", 5, { parent: "root", status: "idle", agent: "finisher" }),
      makeThread("h-unloaded", 6, { parent: "root", status: "idle", agent: "quiet" }),
    ]);

    const transcripts: Record<string, Transcript> = {
      "h-stream": makeTranscript([
        { seq: 1, ts: startIso, kind: { type: "turn_started", target: { provider: "claude", model: "opus" } } },
        { seq: 2, ts: startIso, kind: { type: "reasoning_delta", text: "Planning edits..." } },
        { seq: 3, ts: startIso, kind: { type: "assistant_delta", text: "First line\nWriting final patch\n" } },
      ]),
      "h-think": makeTranscript([
        { seq: 1, ts: startIso, kind: { type: "turn_started", target: { provider: "claude", model: "opus" } } },
        { seq: 2, ts: startIso, kind: { type: "reasoning_delta", text: "Step one\nChecking edge cases" } },
      ]),
      "h-tool": makeTranscript([
        { seq: 1, ts: startIso, kind: { type: "turn_started", target: { provider: "claude", model: "opus" } } },
        { seq: 2, ts: startIso, kind: { type: "reasoning", text: "Let me run tests" } },
        {
          seq: 3,
          ts: startIso,
          kind: { type: "tool_call", id: "t-1", name: "Bash", input: { command: "npm test" } },
        },
      ]),
      "h-compact": makeTranscript([
        { seq: 1, ts: startIso, kind: { type: "turn_started", target: { provider: "claude", model: "opus" } } },
      ]),
      "h-done": makeTranscript([
        { seq: 1, ts: startIso, kind: { type: "turn_started", target: { provider: "claude", model: "opus" } } },
        {
          seq: 2,
          ts: startIso,
          kind: { type: "tool_call", id: "t-2", name: "Read", input: { file_path: "src/app.ts" } },
        },
        { seq: 3, ts: startIso, kind: { type: "tool_result", id: "t-2", output: "ok" } },
        {
          seq: 4,
          ts: startIso,
          kind: { type: "assistant_message", text: "\nFixed the selector bug in Sidebar.\nMore details." },
        },
        { seq: 5, ts: startIso, kind: { type: "turn_completed", stop: "completed" } },
      ]),
    };

    const overview = buildHelpersOverview(threads, transcripts, "root", NOON);
    const byRow = Object.fromEntries(overview.rows.map((r) => [r.id, r]));

    expect(byRow["h-stream"]!.latestActivity).toBe("Writing final patch");
    expect(byRow["h-stream"]!.startedAt).toBe(startIso);
    expect(byRow["h-stream"]!.stepCount).toBe(0);

    expect(byRow["h-think"]!.latestActivity).toBe("Checking edge cases");
    expect(byRow["h-think"]!.startedAt).toBe(startIso);

    expect(byRow["h-tool"]!.latestActivity).toBe("Running npm test");
    expect(byRow["h-tool"]!.stepCount).toBe(2);

    expect(byRow["h-compact"]!.compacting).toBe(true);
    expect(byRow["h-compact"]!.startedAt).toBe(compactIso);

    expect(byRow["h-done"]!.latestActivity).toBe("Fixed the selector bug in Sidebar.");
    expect(byRow["h-done"]!.stepCount).toBe(1);

    expect(byRow["h-unloaded"]!.latestActivity).toBeNull();
    expect(byRow["h-unloaded"]!.stepCount).toBe(0);
    expect(byRow["h-unloaded"]!.startedAt).toBe(threads["h-unloaded"]!.meta.updated_at);
  });

  it("supports optional machineNames for remote helpers and formats singular/mixed summaries", () => {
    const threads = byId([
      makeThread("root", 10),
      makeThread("remote-1", 1, { parent: "root", status: "running", agent: "worker" }),
      makeThread("local-1", 2, { parent: "root", status: "waiting_approval", agent: "reviewer" }),
      makeThread("local-2", 3, { parent: "root", status: "idle", agent: "explorer" }),
    ]);

    const overview = buildHelpersOverview(threads, {}, "root", NOON, { "remote-1": "Workstation" });
    const remote = overview.rows.find((row) => row.id === "remote-1")!;
    const local = overview.rows.find((row) => row.id === "local-1")!;
    expect(remote.machineName).toBe("Workstation");
    expect(local.machineName).toBeNull();
    expect(overview.summaryLine).toBe("1 working · 1 needs you · 1 done");
  });

  it("extracts open approval and error activity and handles cycles cleanly", () => {
    const ts = new Date(NOON - 60_000).toISOString();
    const threads = byId([
      makeThread("root", 10),
      makeThread("h-ask", 1, { parent: "root", status: "waiting_approval", agent: "runner" }),
      makeThread("h-err", 2, { parent: "root", status: "error", agent: "builder" }),
      makeThread("h-user-only", 3, { parent: "root", status: "idle", agent: "quiet" }),
      makeThread("cyc-1", 1, { parent: "cyc-2", status: "running" }),
      makeThread("cyc-2", 1, { parent: "cyc-1", status: "running" }),
    ]);
    const transcripts: Record<string, Transcript> = {
      "h-ask": makeTranscript([
        {
          seq: 1,
          ts,
          kind: { type: "approval_request", id: "a-1", tool: "Bash", summary: "Run npm run build" },
        },
      ]),
      "h-err": makeTranscript([
        { seq: 1, ts, kind: { type: "error", message: "The account's limit was reached." } },
      ]),
      "h-user-only": makeTranscript([{ seq: 1, ts, kind: { type: "user_message", text: "Check logs" } }]),
    };

    const overview = buildHelpersOverview(threads, transcripts, "root", NOON);
    expect(overview.rows.map((r) => r.id)).toEqual(["h-ask", "h-err", "h-user-only"]);
    expect(overview.rows[0]!.latestActivity).toBe("Run npm run build");
    expect(overview.rows[1]!.latestActivity).toBe("The account's limit was reached.");
    expect(overview.rows[2]!.latestActivity).toBeNull();
  });

  it("renders HelpersPane empty state cleanly via SSR without unstable selectors", async () => {
    const React = await import("react");
    const { renderToString } = await import("react-dom/server");
    const { HelpersPane } = await import("../components/HelpersPane");

    const html = renderToString(
      React.createElement(HelpersPane, {
        thread: makeThread("root-empty", 5),
        onClose: () => undefined,
      }),
    ).replace(/<!-- -->/g, "");

    expect(html).toContain("Helpers");
    expect(html).toContain("No sub-agents in this thread yet.");
    expect(html).toContain("/swarm");
  });

  it("includes linked remote_helpers with machineName badges, live transcript status, and offline placeholders", () => {
    const startIso = new Date(NOON - 45_000).toISOString();
    const threads = byId([
      makeThread("captain", 10, {
        remote_helpers: [
          {
            machine_id: "mac-1",
            machine_name: "Mac Studio",
            thread_id: "remote-ios",
            agent: "test-writer",
            title: "test-writer: Run iOS simulator suite",
          },
          {
            machine_id: "linux-1",
            machine_name: "Build Box",
            thread_id: "remote-offline",
            agent: "debugger",
            title: "debugger: Check Linux release",
          },
          {
            machine_id: "linux-1",
            machine_name: "Build Box",
            thread_id: "remote-archived",
            agent: "explorer",
            title: "explorer: Old archived check",
          },
        ],
      }),
      makeThread("local-done", 5, { parent: "captain", status: "idle", agent: "reviewer" }),
      // Remote thread exists in state.threads with parent: null on the remote engine
      makeThread("remote-ios", 1, {
        parent: null,
        title: "test-writer: Run iOS simulator suite",
        project_dir: "/Users/dev/octet",
        target: { provider: "codex", model: "gpt-5.4" },
        status: "running",
      }),
      makeThread("remote-archived", 2, {
        parent: null,
        status: "running",
        archived: true,
      }),
    ]);

    const transcripts: Record<string, Transcript> = {
      "remote-ios": makeTranscript([
        { seq: 1, ts: startIso, kind: { type: "turn_started", target: { provider: "codex", model: "gpt-5.4" } } },
        {
          seq: 2,
          ts: startIso,
          kind: { type: "tool_call", id: "t-ios", name: "Bash", input: { command: "xcodebuild test" } },
        },
      ]),
    };

    const overview = buildHelpersOverview(threads, transcripts, "captain", NOON);
    expect(overview.rows.map((r) => r.id)).toEqual(["remote-ios", "local-done", "remote-offline"]);
    expect(overview.counts).toEqual({ total: 3, working: 1, needsYou: 0, done: 1, failed: 0 });
    expect(overview.summaryLine).toBe("1 working · 1 done · 1 offline");

    const onlineRemote = overview.rows[0]!;
    expect(onlineRemote.machineName).toBe("Mac Studio");
    expect(onlineRemote.role).toBe("test-writer");
    expect(onlineRemote.status).toBe("running");
    expect(onlineRemote.offline).toBe(false);
    expect(onlineRemote.latestActivity).toBe("Running xcodebuild test");
    expect(onlineRemote.stepCount).toBe(1);

    const offlineRemote = overview.rows[2]!;
    expect(offlineRemote.machineName).toBe("Build Box");
    expect(offlineRemote.role).toBe("debugger");
    expect(offlineRemote.title).toBe("debugger: Check Linux release");
    expect(offlineRemote.offline).toBe(true);
    expect(offlineRemote.latestActivity).toBe("On Build Box");
  });
});
