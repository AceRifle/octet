import { describe, expect, it } from "vitest";

import {
  duration,
  keepsItsPlace,
  opensByItself,
  stabilizeTimeline,
  summarizeBurst,
  timeline,
  workHeading,
  workLine,
  workSteps,
  workSummary,
  type Entry,
} from "./timeline";
import { applyEvents, EMPTY, shortFileName, toolCategory, type Item, type Transcript } from "./transcript";
import type { EventKind, OctetEvent } from "./types";

const OPUS = { provider: "claude", model: "opus", effort: "high" };

/** Stored events at the given times (seconds after the start), numbered from 0. */
function at(...events: [number, EventKind][]): OctetEvent[] {
  return events.map(([seconds, kind], seq) => ({ seq, ts: new Date(Date.UTC(2026, 0, 1) + seconds * 1000).toISOString(), kind }));
}

const IDLE = { busy: false, pending: [] as string[] };

function work(entries: Entry[]): Extract<Entry, { kind: "work" }>[] {
  return entries.filter((entry): entry is Extract<Entry, { kind: "work" }> => entry.kind === "work");
}

/** What is drawn, in short: the items' types, and each turn's work as `work(…)`. */
function shape(entries: Entry[]): string[] {
  return entries.map((entry) =>
    entry.kind === "item" ? entry.item.type : `work(${entry.items.map((inside) => inside.item.type).join(",")})`,
  );
}

/** A finished turn: a question, two tools, a thought, a word between, the answer. Took 2m 14s. */
function oneTurn(): Transcript {
  return applyEvents(
    EMPTY,
    at(
      [0, { type: "user_message", text: "fix it" }],
      [0, { type: "turn_started", target: OPUS }],
      [3, { type: "reasoning", text: "Look first." }],
      [5, { type: "tool_call", id: "c1", name: "Read", input: { file_path: "a.ts" } }],
      [6, { type: "tool_result", id: "c1", output: "…", is_error: false }],
      [7, { type: "assistant_message", text: "Now the fix." }],
      [9, { type: "tool_call", id: "c2", name: "Edit", input: { file_path: "a.ts" } }],
      [10, { type: "tool_result", id: "c2", output: "ok", is_error: false }],
      [130, { type: "assistant_message", text: "Done: it rounds now." }],
      [134, { type: "turn_completed", stop: "completed" }],
    ),
  );
}

describe("a turn's start and end", () => {
  it("are kept from its events, by where the turn begins", () => {
    const transcript = oneTurn();
    expect(transcript.times).toEqual([
      { at: 1, started: "2026-01-01T00:00:00.000Z", ended: "2026-01-01T00:02:14.000Z" },
    ]);
  });

  it("stay open while the turn runs", () => {
    const transcript = applyEvents(
      EMPTY,
      at([0, { type: "user_message", text: "go" }], [0, { type: "turn_started", target: OPUS }]),
    );
    expect(transcript.times).toEqual([{ at: 1, started: "2026-01-01T00:00:00.000Z", ended: null }]);
  });

  it("go with the messages that were gone back over", () => {
    let transcript = applyEvents(
      EMPTY,
      at(
        [0, { type: "user_message", text: "one" }],
        [0, { type: "turn_started", target: OPUS }],
        [2, { type: "tool_call", id: "c1", name: "Bash", input: { command: "ls" } }],
        [4, { type: "turn_completed", stop: "completed" }],
        [10, { type: "user_message", text: "two" }],
        [10, { type: "turn_started", target: OPUS }],
        [12, { type: "turn_completed", stop: "completed" }],
      ),
    );
    expect(transcript.times).toHaveLength(2);
    transcript = applyEvents(transcript, [{ seq: 7, ts: "2026-01-01T00:01:00Z", kind: { type: "rewound", to_seq: 4 } }]);
    expect(transcript.times).toEqual([
      { at: 1, started: "2026-01-01T00:00:00.000Z", ended: "2026-01-01T00:00:04.000Z" },
    ]);
  });
});

describe("a turn's work", () => {
  it("is folded under one line, from its first tool or thought to its last", () => {
    const transcript = oneTurn();
    const entries = timeline(transcript.items, transcript.times, IDLE);
    // The question, the work (with the word said between), then the answer on its own.
    expect(shape(entries)).toEqual(["user", "work(thinking,tool,assistant,tool)", "assistant"]);
    const [group] = work(entries);
    expect(group).toMatchObject({ steps: 3, took: 134_000, live: false, asks: false, failed: false });
    expect(group!.key).toBe(transcript.items[1]!.key);
    expect(workLine(group!)).toBe("Worked for 2m 14s");
    expect(opensByItself(group!)).toBe(false);
  });

  it("is one group per turn", () => {
    const transcript = applyEvents(
      EMPTY,
      at(
        [0, { type: "user_message", text: "one" }],
        [0, { type: "turn_started", target: OPUS }],
        [1, { type: "tool_call", id: "c1", name: "Bash", input: { command: "ls" } }],
        [2, { type: "assistant_message", text: "first" }],
        [45, { type: "turn_completed", stop: "completed" }],
        [50, { type: "user_message", text: "two" }],
        [50, { type: "turn_started", target: OPUS }],
        [51, { type: "assistant_message", text: "second, without tools" }],
        [52, { type: "turn_completed", stop: "completed" }],
      ),
    );
    const entries = timeline(transcript.items, transcript.times, IDLE);
    expect(shape(entries)).toEqual(["user", "work(tool)", "assistant", "user", "assistant"]);
    expect(workLine(work(entries)[0]!)).toBe("Worked for 45s");
  });

  it("says only that it worked when how long it took is not known (its steps go in the tooltip)", () => {
    // All written at the same moment (an older log, the pretend engine): no time worth saying.
    const transcript = applyEvents(
      EMPTY,
      at(
        [0, { type: "user_message", text: "go" }],
        [0, { type: "turn_started", target: OPUS }],
        [0, { type: "tool_call", id: "c1", name: "Bash", input: { command: "ls" } }],
        [0, { type: "tool_call", id: "c2", name: "Bash", input: { command: "pwd" } }],
        [0, { type: "turn_completed", stop: "completed" }],
      ),
    );
    const [group] = work(timeline(transcript.items, transcript.times, IDLE));
    expect(workLine(group!)).toBe("Worked");
    expect(workSteps(group!)).toBe("2 steps");
    // Without any turn events at all.
    const bare = applyEvents(EMPTY, at([0, { type: "tool_call", id: "c1", name: "Bash", input: { command: "ls" } }]));
    const [alone] = work(timeline(bare.items, bare.times, IDLE));
    expect(alone!.took).toBeNull();
    expect(workLine(alone!)).toBe("Worked");
    expect(workSteps(alone!)).toBe("1 step");
  });

  it("is open while the turn runs, and says so", () => {
    const transcript = applyEvents(
      EMPTY,
      at(
        [0, { type: "user_message", text: "go" }],
        [0, { type: "turn_started", target: OPUS }],
        [5, { type: "tool_call", id: "c1", name: "Bash", input: { command: "npm test" } }],
      ),
    );
    const [group] = work(timeline(transcript.items, transcript.times, { busy: true, pending: [] }));
    expect(group).toMatchObject({ live: true, took: null });
    expect(opensByItself(group!)).toBe(true);
    expect(workLine(group!)).toBe("Working…");
    expect(workSteps(group!)).toBe("1 step");
    // Only the newest turn is the one running.
    const done = oneTurn();
    const both = applyEvents(done, [
      { seq: 10, ts: "2026-01-01T00:05:00Z", kind: { type: "user_message", text: "again" } },
      { seq: 11, ts: "2026-01-01T00:05:00Z", kind: { type: "turn_started", target: OPUS } },
      { seq: 12, ts: "2026-01-01T00:05:01Z", kind: { type: "tool_call", id: "c9", name: "Bash", input: { command: "ls" } } },
    ]);
    const groups = work(timeline(both.items, both.times, { busy: true, pending: [] }));
    expect(groups.map((entry) => entry.live)).toEqual([false, true]);
    expect(workLine(groups[0]!)).toBe("Worked for 2m 14s");
  });

  it("keeps the previous finished turn folded while compacting", () => {
    const done = oneTurn();
    const groups = work(timeline(done.items, done.times, { busy: true, pending: [], compacting: true }));
    expect(groups).toHaveLength(1);
    expect(groups[0]!.live).toBe(false);
    expect(opensByItself(groups[0]!)).toBe(false);
    expect(workLine(groups[0]!)).toBe("Worked for 2m 14s");
  });

  it("is open when it asks for an OK, and the request stays in view when folded", () => {
    const transcript = applyEvents(
      EMPTY,
      at(
        [0, { type: "user_message", text: "deploy" }],
        [0, { type: "turn_started", target: OPUS }],
        [1, { type: "tool_call", id: "c1", name: "Bash", input: { command: "ls" } }],
        [2, { type: "approval_request", id: "a1", tool: "Bash", summary: "rm -rf build" }],
      ),
    );
    const [group] = work(timeline(transcript.items, transcript.times, { busy: true, pending: ["a1"] }));
    // (The request comes after the last tool: it stands on its own, under the work.)
    expect(shape(timeline(transcript.items, transcript.times, { busy: true, pending: ["a1"] }))).toEqual([
      "user",
      "work(tool)",
      "approval",
    ]);
    expect(group!.asks).toBe(true);
    expect(opensByItself(group!)).toBe(true);
    // A request between two tools is inside the group, and keeps its place there when it is folded.
    const between = applyEvents(transcript, [
      { seq: 4, ts: "2026-01-01T00:00:03Z", kind: { type: "approval_resolved", id: "a1", decision: "allow" } },
      { seq: 5, ts: "2026-01-01T00:00:04Z", kind: { type: "tool_call", id: "c2", name: "Bash", input: { command: "pwd" } } },
      { seq: 6, ts: "2026-01-01T00:00:09Z", kind: { type: "turn_completed", stop: "completed" } },
    ]);
    const [after] = work(timeline(between.items, between.times, IDLE));
    expect(after!.items.map((inside) => inside.item.type)).toEqual(["tool", "approval", "tool"]);
    expect(after!.asks).toBe(false);
    expect(after!.items.filter((inside) => keepsItsPlace(inside.item)).map((inside) => inside.item.type)).toEqual(["approval"]);
  });

  it("folds leading assistant progress commentary before the first tool while keeping preceding switch/info and final answer outside", () => {
    const transcript = applyEvents(
      EMPTY,
      at(
        [0, { type: "user_message", text: "fix it" }],
        [0, { type: "turn_started", target: OPUS }],
        [1, { type: "info", text: "Using workspace copy." }],
        [2, { type: "assistant_message", text: "Let me inspect the files first." }],
        [3, { type: "tool_call", id: "c1", name: "Read", input: { file_path: "a.ts" } }],
        [4, { type: "tool_result", id: "c1", output: "ok", is_error: false }],
        [5, { type: "assistant_message", text: "Found it, applying the edit." }],
        [6, { type: "tool_call", id: "c2", name: "Edit", input: { file_path: "a.ts" } }],
        [7, { type: "tool_result", id: "c2", output: "ok", is_error: false }],
        [8, { type: "assistant_message", text: "All fixed." }],
        [10, { type: "turn_completed", stop: "completed" }],
      ),
    );
    const entries = timeline(transcript.items, transcript.times, IDLE);
    expect(shape(entries)).toEqual(["user", "info", "work(assistant,tool,assistant,tool)", "assistant"]);
    const [group] = work(entries);
    expect(group!.steps).toBe(2);
    expect(group!.key).toBe(transcript.items[2]!.key);
    expect(group!.items.filter((inside) => keepsItsPlace(inside.item))).toHaveLength(0);
  });

  it("stays collapsed when finished even if an intermediate tool failed, while keeping fatal errors visible", () => {
    const failedTool = applyEvents(
      EMPTY,
      at(
        [0, { type: "user_message", text: "test" }],
        [0, { type: "turn_started", target: OPUS }],
        [1, { type: "tool_call", id: "c1", name: "Bash", input: { command: "npm test" } }],
        [9, { type: "tool_result", id: "c1", output: "1 failed", is_error: true }],
        [10, { type: "turn_completed", stop: "completed" }],
      ),
    );
    const [one] = work(timeline(failedTool.items, failedTool.times, IDLE));
    expect(one!.failed).toBe(true);
    expect(opensByItself(one!)).toBe(false);

    const failedTurn = applyEvents(
      EMPTY,
      at(
        [0, { type: "user_message", text: "test" }],
        [0, { type: "turn_started", target: OPUS }],
        [1, { type: "tool_call", id: "c1", name: "Bash", input: { command: "ls" } }],
        [2, { type: "tool_result", id: "c1", output: "ok", is_error: false }],
        [3, { type: "error", message: "The connection was lost." }],
        [3, { type: "turn_completed", stop: "failed" }],
      ),
    );
    const entries = timeline(failedTurn.items, failedTurn.times, IDLE);
    // The error is never folded away: it stands after the work, where it happened.
    expect(shape(entries)).toEqual(["user", "work(tool)", "error"]);
    expect(work(entries)[0]!.failed).toBe(true);
    expect(opensByItself(work(entries)[0]!)).toBe(false);
    expect(keepsItsPlace(entries[2]!.kind === "item" ? entries[2]!.item : failedTurn.items[0]!)).toBe(true);
  });

  it("leaves a conversation without tools as it is", () => {
    const transcript = applyEvents(
      EMPTY,
      at(
        [0, { type: "user_message", text: "hello" }],
        [0, { type: "turn_started", target: OPUS }],
        [2, { type: "assistant_message", text: "Hello." }],
        [2, { type: "turn_completed", stop: "completed" }],
        [3, { type: "info", text: "Octet note" }],
      ),
    );
    expect(shape(timeline(transcript.items, transcript.times, IDLE))).toEqual(["user", "assistant", "info"]);
  });

  it("starts a new turn at a divider and after going back", () => {
    const transcript = applyEvents(
      EMPTY,
      at(
        [0, { type: "tool_call", id: "c1", name: "Bash", input: { command: "ls" } }],
        [1, { type: "cleared" }],
        [2, { type: "tool_call", id: "c2", name: "Bash", input: { command: "pwd" } }],
      ),
    );
    expect(shape(timeline(transcript.items, transcript.times, IDLE))).toEqual(["work(tool)", "cleared", "work(tool)"]);

    const compacted = applyEvents(
      EMPTY,
      at(
        [0, { type: "tool_call", id: "c1", name: "Bash", input: { command: "ls" } }],
        [1, { type: "compacted", summary: "Short summary." }],
        [2, { type: "tool_call", id: "c2", name: "Bash", input: { command: "pwd" } }],
      ),
    );
    expect(shape(timeline(compacted.items, compacted.times, IDLE))).toEqual(["work(tool)", "compacted", "work(tool)"]);
  });
});

describe("the lines that keep their place", () => {
  it("are the requests for an OK, errors, notes, switches and stops", () => {
    const transcript = applyEvents(
      EMPTY,
      at(
        [0, { type: "user_message", text: "x" }],
        [0, { type: "approval_request", id: "a1", tool: "Bash", summary: "ls" }],
        [0, { type: "error", message: "No." }],
        [0, { type: "info", text: "A note" }],
        [0, { type: "target_changed", target: OPUS }],
        [0, { type: "turn_completed", stop: "interrupted" }],
        [0, { type: "tool_call", id: "c1", name: "Bash", input: { command: "ls" } }],
        [0, { type: "assistant_message", text: "y" }],
      ),
    );
    const kept = Object.fromEntries(transcript.items.map((item) => [item.type, keepsItsPlace(item)]));
    expect(kept).toMatchObject({ user: true, approval: true, error: true, info: true, stopped: true, tool: false, assistant: false });
  });
});

describe("how long, in words", () => {
  it("is seconds, minutes and seconds, or hours and minutes", () => {
    expect(duration(45_000)).toBe("45s");
    expect(duration(59_400)).toBe("59s");
    expect(duration(134_000)).toBe("2m 14s");
    expect(duration(3_900_000)).toBe("1h 5m");
  });
});

describe("workSummary and startedAt", () => {
  it("populates startedAt from the turn's first TurnTime.started on live and completed entries, and null without turn times", () => {
    const completed = oneTurn();
    const [doneGroup] = work(timeline(completed.items, completed.times, IDLE));
    expect(doneGroup!.live).toBe(false);
    expect(doneGroup!.startedAt).toBe("2026-01-01T00:00:00.000Z");

    const liveTranscript = applyEvents(
      EMPTY,
      at(
        [10, { type: "user_message", text: "run" }],
        [12, { type: "turn_started", target: OPUS }],
        [15, { type: "tool_call", id: "c1", name: "Bash", input: { command: "npm test" } }],
      ),
    );
    const [liveGroup] = work(timeline(liveTranscript.items, liveTranscript.times, { busy: true, pending: [] }));
    expect(liveGroup!.live).toBe(true);
    expect(liveGroup!.startedAt).toBe("2026-01-01T00:00:12.000Z");

    const multiTurnTimes = applyEvents(
      EMPTY,
      at(
        [0, { type: "user_message", text: "go" }],
        [5, { type: "turn_started", target: OPUS }],
        [6, { type: "tool_call", id: "c1", name: "Bash", input: { command: "ls" } }],
        [10, { type: "turn_completed", stop: "completed" }],
        [20, { type: "turn_started", target: OPUS }],
        [22, { type: "tool_call", id: "c2", name: "Read", input: { file_path: "a.ts" } }],
        [25, { type: "turn_completed", stop: "completed" }],
      ),
    );
    const [multiGroup] = work(timeline(multiTurnTimes.items, multiTurnTimes.times, IDLE));
    expect(multiGroup!.startedAt).toBe("2026-01-01T00:00:05.000Z");

    const bare = applyEvents(EMPTY, at([0, { type: "tool_call", id: "c1", name: "Bash", input: { command: "ls" } }]));
    const [noTimeGroup] = work(timeline(bare.items, bare.times, IDLE));
    expect(noTimeGroup!.startedAt).toBeNull();
  });

  it("returns Working… for live entries", () => {
    const transcript = applyEvents(
      EMPTY,
      at(
        [0, { type: "user_message", text: "go" }],
        [0, { type: "turn_started", target: OPUS }],
        [2, { type: "tool_call", id: "c1", name: "Bash", input: { command: "ls" } }],
      ),
    );
    const [group] = work(timeline(transcript.items, transcript.times, { busy: true, pending: [] }));
    expect(workSummary(group!)).toBe("Working…");
  });

  it("summarizes mixed tool counts with duration when took >= 1000", () => {
    const transcript = applyEvents(
      EMPTY,
      at(
        [0, { type: "user_message", text: "fix" }],
        [0, { type: "turn_started", target: OPUS }],
        [1, { type: "tool_call", id: "c1", name: "Bash", input: { command: "npm test" } }],
        [2, { type: "tool_call", id: "c2", name: "shell", input: { command: "git status" } }],
        [3, { type: "tool_call", id: "c3", name: "Read", input: { file_path: "a.ts" } }],
        [4, { type: "tool_call", id: "c4", name: "Edit", input: { file_path: "a.ts" } }],
        [134, { type: "turn_completed", stop: "completed" }],
      ),
    );
    const [group] = work(timeline(transcript.items, transcript.times, IDLE));
    expect(group!.took).toBe(134_000);
    expect(workSummary(group!)).toBe("Ran 2 commands, read a file, edited a file · 2m 14s");
  });

  it("omits duration when took is null or under 1000ms", () => {
    const bare = applyEvents(EMPTY, at([0, { type: "tool_call", id: "c1", name: "Bash", input: { command: "ls" } }]));
    const [nullTook] = work(timeline(bare.items, bare.times, IDLE));
    expect(nullTook!.took).toBeNull();
    expect(workSummary(nullTook!)).toBe("Ran a command");

    const fast = applyEvents(EMPTY, [
      { seq: 0, ts: "2026-01-01T00:00:00.000Z", kind: { type: "user_message", text: "ls" } },
      { seq: 1, ts: "2026-01-01T00:00:00.000Z", kind: { type: "turn_started", target: OPUS } },
      { seq: 2, ts: "2026-01-01T00:00:00.100Z", kind: { type: "tool_call", id: "c1", name: "Bash", input: { command: "ls" } } },
      { seq: 3, ts: "2026-01-01T00:00:00.800Z", kind: { type: "turn_completed", stop: "completed" } },
    ]);
    const [subSecond] = work(timeline(fast.items, fast.times, IDLE));
    expect(subSecond!.took).toBe(800);
    expect(workSummary(subSecond!)).toBe("Ran a command");
  });

  it("summarizes thinking-only turns with or without duration", () => {
    const withTime = applyEvents(
      EMPTY,
      at(
        [0, { type: "user_message", text: "think" }],
        [0, { type: "turn_started", target: OPUS }],
        [5, { type: "reasoning", text: "Considering options." }],
        [12, { type: "turn_completed", stop: "completed" }],
      ),
    );
    const [timedGroup] = work(timeline(withTime.items, withTime.times, IDLE));
    expect(workSummary(timedGroup!)).toBe("Thought for 12s");

    const withoutTime = applyEvents(EMPTY, at([0, { type: "reasoning", text: "Quick thought." }]));
    const [untimedGroup] = work(timeline(withoutTime.items, withoutTime.times, IDLE));
    expect(untimedGroup!.took).toBeNull();
    expect(workSummary(untimedGroup!)).toBe("Thought");
  });
});

describe("workHeading and summarizeBurst", () => {
  type BurstTool = Extract<Item, { type: "tool" }>;
  type BurstThought = Extract<Item, { type: "thinking" }>;

  function mkTool(partial: Partial<BurstTool> & { name: string; summary?: string }): BurstTool {
    return {
      type: "tool",
      key: 1,
      seq: 1,
      id: "c1",
      summary: partial.summary ?? partial.name,
      result: { isError: false, output: "ok" },
      ...partial,
    };
  }

  it("formats workHeading for worked, thought, untimed, and live turns", () => {
    const done = oneTurn();
    const [workedTimed] = work(timeline(done.items, done.times, IDLE));
    expect(workHeading(workedTimed!)).toBe("Worked for 2m 14s");

    const bare = applyEvents(EMPTY, at([0, { type: "tool_call", id: "c1", name: "Bash", input: { command: "ls" } }]));
    const [workedUntimed] = work(timeline(bare.items, bare.times, IDLE));
    expect(workHeading(workedUntimed!)).toBe("Worked");

    const live = applyEvents(
      EMPTY,
      at(
        [0, { type: "user_message", text: "go" }],
        [0, { type: "turn_started", target: OPUS }],
        [1, { type: "tool_call", id: "c1", name: "Bash", input: { command: "ls" } }],
      ),
    );
    const [working] = work(timeline(live.items, live.times, { busy: true, pending: [] }));
    expect(workHeading(working!)).toBe("Working…");

    const thoughtTimedTranscript = applyEvents(
      EMPTY,
      at(
        [0, { type: "user_message", text: "think" }],
        [0, { type: "turn_started", target: OPUS }],
        [5, { type: "reasoning", text: "Weighing options." }],
        [12, { type: "turn_completed", stop: "completed" }],
      ),
    );
    const [thoughtTimed] = work(timeline(thoughtTimedTranscript.items, thoughtTimedTranscript.times, IDLE));
    expect(workHeading(thoughtTimed!)).toBe("Thought for 12s");

    const thoughtUntimedTranscript = applyEvents(EMPTY, at([0, { type: "reasoning", text: "Quick." }]));
    const [thoughtUntimed] = work(timeline(thoughtUntimedTranscript.items, thoughtUntimedTranscript.times, IDLE));
    expect(workHeading(thoughtUntimed!)).toBe("Thought");
  });

  it("classifies computer_* tools and extracts shortFileName cleanly", () => {
    expect(toolCategory({ name: "computer_screenshot" })).toBe("computer");
    expect(toolCategory({ name: "mcp__octet__computer_act" })).toBe("computer");
    expect(toolCategory({ name: "octet.computer_launch" })).toBe("computer");
    expect(toolCategory({ name: "mcp__octet__tool_search" })).toBe("search");
    expect(shortFileName("src/lib/timeline.ts:10-20")).toBe("timeline.ts");
    expect(shortFileName("C:\\tmp\\rtl-form.png …")).toBe("rtl-form.png");
    expect(shortFileName("bq59qieen.txt")).toBe("bq59qieen.txt");
    expect(shortFileName("not a file path")).toBeNull();
    expect(shortFileName('{"file_path":"a.ts"}')).toBeNull();
    expect(shortFileName("a\nb.ts")).toBeNull();
    expect(shortFileName("")).toBeNull();
    expect(shortFileName(undefined)).toBeNull();
  });

  it("summarizes browser + 10 commands", () => {
    const burst = [
      mkTool({ name: "mcp__octet__browser_open", summary: "Opened localhost:3000" }),
      ...Array.from({ length: 10 }, (_, idx) =>
        mkTool({ key: idx + 2, id: `cmd-${idx}`, name: "Bash", summary: "npm test", command: "npm test" }),
      ),
    ];
    expect(summarizeBurst(burst, { live: false })).toEqual({
      label: "Used the browser, ran 10 commands",
      secondary: null,
      icon: "globe",
      running: false,
      failed: 0,
    });
  });

  it("summarizes single file read + command", () => {
    const burst = [
      mkTool({ name: "Read", summary: "C:\\work\\bq59qieen.txt" }),
      mkTool({ name: "Bash", summary: "ls", command: "ls" }),
    ];
    expect(summarizeBurst(burst, { live: false })).toEqual({
      label: "Read bq59qieen.txt, ran a command",
      secondary: null,
      icon: "terminal",
      running: false,
      failed: 0,
    });
  });

  it("summarizes command + failed single file read + thread_send", () => {
    const burst = [
      mkTool({ name: "Bash", summary: "ls", command: "ls" }),
      mkTool({ name: "Read", summary: "downloads/rtl-form.png", result: { isError: true, output: "ENOENT" } }),
      mkTool({ name: "mcp__octet__thread_send", summary: "Messaged thread abcdef12" }),
    ];
    expect(summarizeBurst(burst, { live: false })).toEqual({
      label: "Ran a command, tried to read rtl-form.png, messaged agent, 1 failed",
      secondary: null,
      icon: "terminal",
      running: false,
      failed: 1,
    });
  });

  it("summarizes live running command", () => {
    const burst = [mkTool({ name: "Bash", summary: "npm test", command: "npm test", result: null })];
    expect(summarizeBurst(burst, { live: true })).toEqual({
      label: "Running a command",
      secondary: null,
      icon: "terminal",
      running: true,
      failed: 0,
    });
  });

  it("summarizes Computer Use tools", () => {
    const single = [mkTool({ name: "mcp__octet__computer_screenshot", summary: "computer_screenshot" })];
    expect(summarizeBurst(single, { live: false })).toEqual({
      label: "Used Computer Use",
      secondary: null,
      icon: "monitor",
      running: false,
      failed: 0,
    });

    const multiple = [
      mkTool({ name: "computer_screenshot" }),
      mkTool({ name: "computer_act" }),
    ];
    expect(summarizeBurst(multiple, { live: false })).toEqual({
      label: "Used Computer Use 2 times",
      secondary: null,
      icon: "monitor",
      running: false,
      failed: 0,
    });
  });

  it("summarizes thinking-only bursts both completed and live", () => {
    const thought: BurstThought = { type: "thinking", key: 1, seq: 1, text: "First line of reasoning\nSecond line" };
    expect(summarizeBurst([thought], { live: false })).toEqual({
      label: "Thought",
      secondary: "First line of reasoning",
      icon: "thinking",
      running: false,
      failed: 0,
    });

    expect(
      summarizeBurst([thought], { live: true, liveThinking: "Earlier thought\nChecking the failing assertion" }),
    ).toEqual({
      label: "Thinking",
      secondary: "Checking the failing assertion",
      icon: "thinking",
      running: true,
      failed: 0,
    });
  });
});

describe("long threads and memoization stability", () => {
  it("computes timeline across 500 turns accurately and quickly", () => {
    const events: [number, EventKind][] = [];
    for (let i = 0; i < 500; i++) {
      const base = i * 10;
      events.push(
        [base, { type: "user_message", text: `turn ${i}` }],
        [base, { type: "turn_started", target: OPUS }],
        [base + 1, { type: "tool_call", id: `c${i}`, name: "Bash", input: { command: `echo ${i}` } }],
        [base + 2, { type: "tool_result", id: `c${i}`, output: `out ${i}`, is_error: false }],
        [base + 3, { type: "assistant_message", text: `done ${i}` }],
        [base + 5, { type: "turn_completed", stop: "completed" }],
      );
    }
    const transcript = applyEvents(EMPTY, at(...events));
    const t0 = performance.now();
    const entries = timeline(transcript.items, transcript.times, IDLE);
    const elapsed = performance.now() - t0;
    const groups = work(entries);
    expect(groups).toHaveLength(500);
    expect(groups[0]!.took).toBe(5_000);
    expect(groups[499]!.took).toBe(5_000);
    expect(groups[499]!.startedAt).toBe(new Date(Date.UTC(2026, 0, 1) + 499 * 10 * 1000).toISOString());
    expect(elapsed).toBeLessThan(200);
  });

  it("stabilizeTimeline preserves exact === identity of earlier finished work entries when new items arrive", () => {
    const turn1 = oneTurn();
    const before = timeline(turn1.items, turn1.times, IDLE);
    const turn2 = applyEvents(turn1, [
      { seq: 10, ts: "2026-01-01T00:05:00Z", kind: { type: "user_message", text: "second" } },
      { seq: 11, ts: "2026-01-01T00:05:00Z", kind: { type: "turn_started", target: OPUS } },
      { seq: 12, ts: "2026-01-01T00:05:01Z", kind: { type: "tool_call", id: "c9", name: "Bash", input: { command: "ls" } } },
    ]);
    const rawAfter = timeline(turn2.items, turn2.times, { busy: true, pending: [] });
    const after = stabilizeTimeline(before, rawAfter);
    const prevWork0 = work(before)[0]!;
    const nextWork0 = work(after)[0]!;
    expect(nextWork0).toBe(prevWork0);

    // When a live work entry receives another tool call, its reference updates while turn 1 stays identical.
    const turn2More = applyEvents(turn2, [
      { seq: 13, ts: "2026-01-01T00:05:02Z", kind: { type: "tool_result", id: "c9", output: "ok", is_error: false } },
      { seq: 14, ts: "2026-01-01T00:05:03Z", kind: { type: "tool_call", id: "c10", name: "Read", input: { file_path: "b.ts" } } },
    ]);
    const afterMore = stabilizeTimeline(after, timeline(turn2More.items, turn2More.times, { busy: true, pending: [] }));
    expect(work(afterMore)[0]).toBe(prevWork0);
    expect(work(afterMore)[1]).not.toBe(work(after)[1]);
  });

  it("keeps agent_notice visible when work is folded and preserves inter-thread user attribution", () => {
    const transcript = applyEvents(
      EMPTY,
      at(
        [0, { type: "user_message", text: "Worker finished", from_thread: "t-worker", from_title: "Worker A" }],
        [0, { type: "turn_started", target: OPUS }],
        [1, { type: "tool_call", id: "c1", name: "Bash", input: { command: "npm test" } }],
        [2, { type: "tool_result", id: "c1", output: "ok", is_error: false }],
        [3, { type: "agent_notice", title: "Preview ready", text: "Running on :5173", urgent: true }],
        [4, { type: "tool_call", id: "c2", name: "Read", input: { file_path: "a.ts" } }],
        [5, { type: "tool_result", id: "c2", output: "ok", is_error: false }],
        [6, { type: "assistant_message", text: "All set." }],
        [7, { type: "turn_completed", stop: "completed" }],
      ),
    );
    const first = transcript.items[0];
    expect(first?.type).toBe("user");
    if (first?.type === "user") {
      expect(first.fromThread).toBe("t-worker");
      expect(first.fromTitle).toBe("Worker A");
    }
    const [group] = work(timeline(transcript.items, transcript.times, IDLE));
    expect(group!.items.map((inside) => inside.item.type)).toEqual(["tool", "agent_notice", "tool"]);
    const kept = group!.items.filter((inside) => keepsItsPlace(inside.item)).map((inside) => inside.item);
    expect(kept).toHaveLength(1);
    expect(kept[0]).toMatchObject({
      type: "agent_notice",
      title: "Preview ready",
      text: "Running on :5173",
      urgent: true,
    });
  });
});
