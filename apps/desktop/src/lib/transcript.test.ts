import { describe, expect, it } from "vitest";

import {
  applyEvents,
  clipOutput,
  EMPTY,
  firstNonEmptyLine,
  isNoteText,
  lastUserMessageKey,
  nextSeq,
  rewoundText,
  threadNotes,
  threadToolName,
  toolCategory,
  toolHeadline,
  toolSummary,
  type Item,
} from "./transcript";
import type { EventKind, OctetEvent } from "./types";

const OPUS = { provider: "claude", model: "opus", effort: "high" };

/** Stored events, numbered from `from`. */
function stored(from: number, ...kinds: EventKind[]): OctetEvent[] {
  return kinds.map((kind, index) => ({ seq: from + index, ts: "2026-01-01T00:00:00Z", kind }));
}

/** Events that are never stored (text while it is being written). */
function passing(...kinds: EventKind[]): OctetEvent[] {
  return kinds.map((kind) => ({ ts: "2026-01-01T00:00:00Z", kind }));
}

describe("transcript", () => {
  it("builds the conversation from events", () => {
    const transcript = applyEvents(
      EMPTY,
      stored(
        0,
        { type: "user_message", text: "hello" },
        { type: "turn_started", target: OPUS, account: "a1" },
        { type: "tool_call", id: "c1", name: "Bash", input: { command: "ls\npwd" } },
        { type: "tool_result", id: "c1", output: "files", is_error: false },
        { type: "assistant_message", text: "done" },
        { type: "turn_completed", stop: "completed" },
      ),
    );
    expect(transcript.items.map((item) => item.type)).toEqual(["user", "tool", "assistant"]);
    expect(transcript.items[1]).toMatchObject({ summary: "ls …", result: { isError: false, output: "files" } });
    expect(nextSeq(transcript)).toBe(6);
  });

  it("shows text while it is written and replaces it with the finished block", () => {
    let transcript = applyEvents(EMPTY, passing({ type: "assistant_delta", text: "Hel" }, { type: "assistant_delta", text: "lo" }));
    expect(transcript.streaming).toBe("Hello");
    expect(transcript.items).toHaveLength(0);
    transcript = applyEvents(transcript, stored(0, { type: "assistant_message", text: "Hello" }));
    expect(transcript.streaming).toBe("");
    expect(transcript.items).toMatchObject([{ type: "assistant", text: "Hello" }]);
  });

  it("keeps text that was cut off before it was finished", () => {
    const transcript = applyEvents(EMPTY, [
      ...passing({ type: "assistant_delta", text: "Half an ans" }),
      ...stored(0, { type: "turn_completed", stop: "interrupted" }),
    ]);
    expect(transcript.items.map((item) => item.type)).toEqual(["assistant", "stopped"]);
  });

  it("drops events it has already seen", () => {
    const first = stored(0, { type: "user_message", text: "one" }, { type: "user_message", text: "two" });
    let transcript = applyEvents(EMPTY, first);
    transcript = applyEvents(transcript, [...first, ...stored(2, { type: "user_message", text: "three" })]);
    expect(transcript.items).toHaveLength(3);
  });

  it("tracks the questions the AI is waiting on", () => {
    let transcript = applyEvents(EMPTY, stored(0, { type: "approval_request", id: "p1", tool: "Bash", summary: "rm x" }));
    expect(transcript.pending).toEqual(["p1"]);
    transcript = applyEvents(transcript, stored(1, { type: "approval_resolved", id: "p1", decision: "deny" }));
    expect(transcript.pending).toEqual([]);
    expect(transcript.items[0]).toMatchObject({ type: "approval", decision: "deny" });
  });

  it("forgets open questions when another model takes over", () => {
    const transcript = applyEvents(
      EMPTY,
      stored(
        0,
        { type: "turn_started", target: OPUS, account: "a1" },
        { type: "approval_request", id: "p1", tool: "Bash", summary: "x" },
        { type: "account_changed", account: "a2" },
      ),
    );
    expect(transcript.pending).toEqual([]);
    expect(transcript.lastTurn?.account).toBe("a2");
  });

  it("says when a thread moved to another model or account, and only then", () => {
    const transcript = applyEvents(
      EMPTY,
      stored(
        0,
        { type: "turn_started", target: OPUS, account: "a1" },
        { type: "turn_completed", stop: "completed" },
        { type: "turn_started", target: { ...OPUS, options: {} }, account: "a1" },
        { type: "turn_completed", stop: "completed" },
        { type: "turn_started", target: { provider: "codex", model: "sol" }, account: "a3" },
      ),
    );
    expect(transcript.items).toMatchObject([{ type: "switch", account: "a3" }]);
  });

  it("skips what a newer engine may send", () => {
    const unknown = { type: "from_the_future", x: 1 } as unknown as EventKind;
    const transcript = applyEvents(EMPTY, stored(0, unknown, { type: "info", text: "still fine" }));
    expect(transcript.items).toMatchObject([{ type: "info" }]);
  });

  it("keeps a thread's notes aside, never as rows of the conversation", () => {
    const OLD_WAY = "Antigravity runs the old way here: this version of Antigravity has no ACP mode (`agy acp`).";
    const NO_OK = "Antigravity cannot ask for your OK through Octet. In this permission mode it skips what needs one.";
    const transcript = applyEvents(
      EMPTY,
      stored(
        0,
        { type: "user_message", text: "hello" },
        { type: "note", text: OLD_WAY },
        // An older engine stored the same facts as ordinary lines.
        { type: "info", text: NO_OK },
        { type: "info", text: "Switched to the account work." },
        { type: "assistant_message", text: "hi" },
        // Said again (a new conversation of the program): listed once, as the newest.
        { type: "note", text: OLD_WAY },
      ),
    );
    expect(transcript.items.map((item) => item.type)).toEqual(["user", "info", "assistant"]);
    expect(transcript.items[1]).toMatchObject({ text: "Switched to the account work." });
    expect(threadNotes(transcript)).toEqual([NO_OK, OLD_WAY]);
    expect(threadNotes(EMPTY)).toEqual([]);
    expect(threadNotes(undefined)).toEqual([]);
  });

  it("takes only the two old Antigravity lines for notes", () => {
    expect(isNoteText("Antigravity runs the old way here: its ACP start failed (boom).")).toBe(true);
    expect(isNoteText("Antigravity cannot ask for your OK through Octet. In this mode…")).toBe(true);
    // The sentence as it is now, without the terminal view's key.
    expect(
      isNoteText(
        "Antigravity cannot ask for your OK through Octet. In this permission mode it skips anything that would need one. " +
          "Choose the permission mode accept-edits or full-auto to let it change files.",
      ),
    ).toBe(true);
    expect(isNoteText("Could not reopen the earlier Antigravity session (gone); starting a new one.")).toBe(false);
    expect(isNoteText("The conversation was compacted.")).toBe(false);
    expect(isNoteText(" Antigravity runs the old way here:")).toBe(false);
  });

  it("does not change the transcript it was given", () => {
    const before = applyEvents(EMPTY, stored(0, { type: "user_message", text: "one" }));
    applyEvents(before, stored(1, { type: "user_message", text: "two" }));
    expect(before.items).toHaveLength(1);
  });
});

describe("going back", () => {
  const done: EventKind = { type: "turn_completed", stop: "completed" };
  /** Three messages with their answers, stored as 1 to 9. */
  const conversation = stored(
    1,
    { type: "user_message", text: "first" },
    { type: "turn_started", target: OPUS, account: "a1" },
    { type: "assistant_message", text: "one" },
    { type: "user_message", text: "second thing\nwith more below" },
    { type: "assistant_message", text: "two" },
    done,
    { type: "user_message", text: "third" },
    { type: "assistant_message", text: "three" },
    done,
  );
  const rewound = (seq: number, to: number, files?: boolean): OctetEvent[] =>
    stored(seq, files === undefined ? { type: "rewound", to_seq: to } : { type: "rewound", to_seq: to, files });
  /** What is on screen, in a few words per item. */
  const shown = (transcript: ReturnType<typeof applyEvents>) =>
    transcript.items.map((item) =>
      item.type === "user" || item.type === "assistant" ? item.text : item.type === "rewound" ? rewoundText(item) : item.type,
    );

  it("knows which stored event every item came from", () => {
    const transcript = applyEvents(EMPTY, [...conversation, ...passing({ type: "info", text: "live only" })]);
    expect(transcript.items.map((item) => item.seq)).toEqual([1, 3, 4, 5, 7, 8, null]);
  });

  it("drops what a rewind undid and says so in one line", () => {
    const transcript = applyEvents(EMPTY, [...conversation, ...rewound(10, 4, true)]);
    expect(shown(transcript)).toEqual(["first", "one", "Went back to before “second thing” (files were put back too)"]);
    expect(nextSeq(transcript)).toBe(11);

    const filesLeft = applyEvents(EMPTY, [...conversation, ...rewound(10, 7)]);
    expect(shown(filesLeft)).toEqual([
      "first",
      "one",
      "second thing\nwith more below",
      "two",
      "Went back to before “third” (files left as they are)",
    ]);
  });

  it("drops text that was being written, open questions, and who was working", () => {
    let transcript = applyEvents(EMPTY, [
      ...conversation,
      ...stored(
        10,
        { type: "user_message", text: "fourth" },
        { type: "turn_started", target: { provider: "codex", model: "sol" }, account: "a3" },
        { type: "approval_request", id: "p1", tool: "Bash", summary: "x" },
      ),
      ...passing({ type: "assistant_delta", text: "half an ans" }, { type: "reasoning_delta", text: "hm" }),
    ]);
    expect(transcript.lastTurn?.account).toBe("a3");
    transcript = applyEvents(transcript, rewound(13, 10));
    expect(transcript).toMatchObject({ streaming: "", thinking: "", pending: [] });
    expect(transcript.lastTurn).toEqual({ target: OPUS, account: "a1" });
    expect(shown(transcript).slice(-2)).toEqual(["three", "Went back to before “fourth” (files left as they are)"]);
    // The next turn on the same model as before is no "switch".
    transcript = applyEvents(
      transcript,
      stored(14, { type: "user_message", text: "again" }, { type: "turn_started", target: OPUS, account: "a1" }),
    );
    expect(transcript.items.some((item) => item.type === "switch")).toBe(false);
  });

  it("goes back twice in a row", () => {
    const transcript = applyEvents(EMPTY, [
      ...conversation,
      ...rewound(10, 7),
      ...stored(11, { type: "user_message", text: "third, again" }, { type: "assistant_message", text: "three b" }),
      ...rewound(13, 11),
      ...stored(14, { type: "user_message", text: "third, once more" }),
    ]);
    expect(shown(transcript)).toEqual([
      "first",
      "one",
      "second thing\nwith more below",
      "two",
      "Went back to before “third” (files left as they are)",
      "Went back to before “third, again” (files left as they are)",
      "third, once more",
    ]);
  });

  it("goes back into a range that holds an earlier rewind", () => {
    const transcript = applyEvents(EMPTY, [
      ...conversation,
      ...rewound(10, 7, true),
      ...stored(11, { type: "user_message", text: "another third" }),
      ...rewound(12, 4),
    ]);
    // The earlier "went back" line is undone with everything else.
    expect(shown(transcript)).toEqual(["first", "one", "Went back to before “second thing” (files left as they are)"]);

    const toTheStart = applyEvents(transcript, rewound(13, 1, true));
    expect(shown(toTheStart)).toEqual(["Went back to before “first” (files were put back too)"]);
    expect(toTheStart.lastTurn).toBeNull();
  });

  it("never uses a key twice, also after going back", () => {
    let transcript = applyEvents(EMPTY, [...conversation, ...rewound(10, 4)]);
    const before = transcript.items.map((item) => item.key);
    transcript = applyEvents(transcript, stored(11, { type: "user_message", text: "new" }));
    const keys = transcript.items.map((item) => item.key);
    expect(new Set(keys).size).toBe(keys.length);
    expect(Math.max(...keys)).toBeGreaterThan(Math.max(...before));
    expect(keys[keys.length - 1]).toBeGreaterThan(6);
  });

  it("cuts a long message short in the line", () => {
    const long = "word ".repeat(40).trim();
    const transcript = applyEvents(EMPTY, [...stored(1, { type: "user_message", text: long }), ...rewound(2, 1)]);
    const line = transcript.items[0];
    expect(line?.type === "rewound" && Array.from(line.message).length).toBeLessThanOrEqual(60);
    expect(line?.type === "rewound" && line.message.endsWith("…")).toBe(true);
  });

  it("marks the messages whose files were recorded", () => {
    const transcript = applyEvents(EMPTY, [
      ...conversation,
      ...stored(
        10,
        { type: "checkpoint", commit: "c1", message_seq: 1 },
        { type: "checkpoint", commit: "c7", message_seq: 7 },
        // One for a message that is not there changes nothing.
        { type: "checkpoint", commit: "c0", message_seq: 40 },
      ),
    ]);
    const marked = transcript.items.flatMap((item) => (item.type === "user" ? [[item.text.split("\n")[0], item.checkpoint]] : []));
    expect(marked).toEqual([
      ["first", true],
      ["second thing", false],
      ["third", true],
    ]);
    expect(transcript.items).toHaveLength(6);
  });

  it("gives the same result for a whole log and for the same events one by one", () => {
    const log = [
      ...conversation.slice(0, 2),
      ...stored(100, { type: "checkpoint", commit: "c1", message_seq: 1 }),
      ...conversation.slice(2),
    ].map((event, index) => ({ ...event, seq: index + 1 }));
    // Now: 1 first, 2 turn, 3 checkpoint, 4 one, 5 second, 6 two, 7 done, 8 third, 9 three, 10 done.
    const all = [
      ...log,
      ...rewound(11, 8, true),
      ...stored(12, { type: "user_message", text: "third b" }, { type: "checkpoint", commit: "c12", message_seq: 12 }),
      ...stored(14, { type: "turn_started", target: OPUS, account: "a2" }, { type: "assistant_message", text: "three b" }, done),
      ...rewound(17, 5),
      ...stored(18, { type: "user_message", text: "second b" }),
    ];
    const replayed = applyEvents(EMPTY, all);

    let live = EMPTY;
    for (const event of all) {
      // While it happens, text arrives in pieces first, and events can come twice.
      if (event.kind.type === "assistant_message") {
        live = applyEvents(live, passing({ type: "assistant_delta", text: event.kind.text.slice(0, 2) }));
      }
      live = applyEvents(live, [event]);
      live = applyEvents(live, [event]);
    }
    const look = (transcript: typeof live) => ({
      ...transcript,
      items: transcript.items.map(({ key: _key, ...rest }) => rest),
      nextKey: 0,
    });
    expect(look(live)).toEqual(look(replayed));
    expect(shown(replayed)).toEqual(["first", "one", "Went back to before “second thing” (files left as they are)", "second b"]);
    expect(replayed.items[0]).toMatchObject({ type: "user", checkpoint: true });
    expect(replayed.lastTurn).toEqual({ target: OPUS, account: "a1" });

    // Catching up after a gap (a second subscription) lands in the same place.
    const caughtUp = applyEvents(applyEvents(EMPTY, all.slice(0, 9)), all.slice(6));
    expect(look(caughtUp)).toEqual(look(replayed));
  });

  it("still skips what it does not know around a rewind", () => {
    const unknown = { type: "from_the_future" } as unknown as EventKind;
    const transcript = applyEvents(EMPTY, [...conversation, ...stored(10, unknown), ...rewound(11, 7), ...stored(12, unknown)]);
    expect(shown(transcript).slice(-1)).toEqual(["Went back to before “third” (files left as they are)"]);
  });
});

describe("toolSummary", () => {
  it("prefers the command, then the file, then the search", () => {
    expect(toolSummary("Bash", { command: "npm test", description: "run tests" })).toBe("npm test");
    expect(toolSummary("Read", { file_path: "a.ts" })).toBe("a.ts");
    expect(toolSummary("Grep", { pattern: "foo" })).toBe("foo");
    expect(toolSummary("shell", { command: ["git", "status"] })).toBe("git status");
  });

  it("falls back to the tool's name", () => {
    expect(toolSummary("Thing", {})).toBe("Thing");
    expect(toolSummary("Thing", null)).toBe("Thing");
  });

  it("gives a browser tool a line of its own under every naming, as event.rs does", () => {
    const open = { url: "http://localhost:3000/login?token=SECRET#x" };
    for (const name of [
      "browser_open",
      "mcp__octet__browser_open",
      "octet.browser_open",
      "octet/browser_open",
      "octet_browser_open",
      "octet__browser_open",
      "browser_open (octet MCP Server)",
    ]) {
      expect(toolSummary(name, open)).toBe("Opened localhost:3000");
    }
    expect(toolSummary("tool", { ...open, title: "browser_open (octet MCP Server)" })).toBe("Opened localhost:3000");
    // A command titled like one shows the command, as any command does.
    const command = { command: "rm -rf .", title: "browser_open (octet MCP Server)" };
    expect(toolSummary("shell", command)).toBe("rm -rf .");
    expect(toolSummary("tool", command)).toBe("rm -rf .");
    expect(toolSummary("edit", { path: "a.txt", title: "octet/browser_open" })).toBe("a.txt");
    expect(toolSummary("mcp__other__browser_open", open)).toBe("http://localhost:3000/login?token=SECRET#x");

    const cases: [string, unknown, string][] = [
      ["browser_open", { port: 5173 }, "Opened localhost:5173"],
      ["browser_open", { url: "https://www.example.com/a/b?q=1" }, "Opened example.com"],
      ["browser_open", { url: "https://me:pw@example.org:8443/x" }, "Opened example.org:8443"],
      ["browser_open", { url: "about:blank" }, "Opened a page"],
      ["browser_open", {}, "Opened a page"],
      ["browser_snapshot", {}, "Read the page"],
      ["browser_snapshot", { screenshot: true }, "Read the page and took a picture of it"],
      ["browser_act", { action: "click", ref: "e3", element: "Save" }, "Clicked “Save”"],
      ["browser_act", { action: "click", ref: "e3" }, "Clicked on the page"],
      ["browser_act", { action: "double_click", ref: "e3", element: "Item" }, "Double-clicked “Item”"],
      ["browser_act", { action: "right_click", ref: "e3", element: "Row" }, "Right-clicked “Row”"],
      ["browser_act", { action: "click", ref: "e3", button: "right" }, "Right-clicked on the page"],
      ["browser_act", { action: "drag", ref: "e1", to_ref: "e2", element: "Card" }, "Dragged “Card”"],
      ["browser_act", { steps: [{ action: "type", ref: "e1", text: "a" }, { action: "click", ref: "e2" }] }, "Ran 2 actions on the page"],
      ["browser_act", { steps: [{ action: "click", ref: "e3", element: "Go" }] }, "Clicked “Go”"],
      ["browser_act", { action: "type", ref: "e4", text: "hunter2", element: "Password field" }, "Typed into “Password field”"],
      ["browser_act", { action: "type", ref: "e4", text: "hunter2" }, "Typed into the page"],
      ["browser_act", { action: "press", key: "Enter" }, "Pressed Enter"],
      ["browser_act", { action: "press", key: "a b c d" }, "Pressed a key"],
      ["browser_act", { action: "choose", ref: "e5", value: "Red" }, "Chose an option in the page"],
      ["browser_act", { action: "check", ref: "e6", element: "I agree" }, "Checked “I agree”"],
      ["browser_act", { action: "uncheck", ref: "e6" }, "Unchecked a box"],
      ["browser_act", { action: "hover", ref: "e7" }, "Pointed at the page"],
      ["browser_act", { action: "scroll", to: "bottom" }, "Scrolled the page"],
      ["browser_act", { action: "dialog", accept: true }, "Answered the page's dialog"],
      ["browser_act", {}, "Acted on the page"],
      ["browser_wait_for", { text: "Saved" }, "Waited for the page"],
      ["browser_evaluate", { script: "document.cookie" }, "Ran script in the page"],
      ["browser_console", { clear: true }, "Read the page's console"],
      ["browser_set", { size: "phone" }, "Set the browser to phone size"],
      ["browser_set", { size: { width: 800, height: 600 }, scheme: "dark" }, "Set the browser to 800 × 600, dark mode"],
      ["browser_set", { scheme: "light" }, "Set the browser to light mode"],
      ["browser_set", {}, "Changed the browser's settings"],
      ["browser_tabs", {}, "Listed the browser's tabs"],
      ["browser_close", { all: true }, "Closed all tabs"],
      ["browser_close", { tab: "t2" }, "Closed tab t2"],
      ["browser_close", {}, "Closed the current tab"],
    ];
    for (const [tool, input, line] of cases) expect(toolSummary(tool, input)).toBe(line);

    const line = toolSummary("browser_act", { action: "click", element: `${"x".repeat(100)}\nmore` });
    expect(Array.from(line).length).toBeLessThan(80);
    expect(line).not.toContain("\n");
    expect(line.endsWith("…”")).toBe(true);
  });
});

describe("tool metadata and headlines", () => {
  function toolItem(name: string, input: unknown): Extract<Item, { type: "tool" }> {
    const transcript = applyEvents(EMPTY, stored(0, { type: "tool_call", id: "c1", name, input }));
    const item = transcript.items[0];
    expect(item?.type).toBe("tool");
    return item as Extract<Item, { type: "tool" }>;
  }

  it("preserves full untruncated multi-line commands while keeping summary single-line", () => {
    const cmd = 'python -c "\nimport os\nprint(1)"';
    const item = toolItem("Bash", { command: cmd });
    expect(item.command).toBe(cmd);
    expect(item.summary).toBe('python -c " …');
    expect(item.inputText).toBeUndefined();
  });

  it("captures full inputText for non-command tools when multi-line or longer than summary", () => {
    const multiLinePrompt = "Line one\nLine two\nLine three";
    const multi = toolItem("delegate", { prompt: multiLinePrompt });
    expect(multi.command).toBeUndefined();
    expect(multi.summary).toBe("Line one …");
    expect(multi.inputText).toBe(multiLinePrompt);

    const longPath = "src/" + "a".repeat(220) + ".ts";
    const longItem = toolItem("Read", { file_path: longPath });
    expect(longItem.inputText).toBe(longPath);
    expect(longItem.summary.length).toBe(200);

    const shortItem = toolItem("Read", { file_path: "src/app.ts" });
    expect(shortItem.inputText).toBeUndefined();
  });

  it("extracts human-readable label from toolSummary or description and uses it in toolHeadline", () => {
    const agy = toolItem("run_command", {
      CommandLine: 'python -c "\nprint(1)"',
      command: 'python -c "\nprint(1)"',
      toolSummary: "Read downloaded files",
    });
    expect(agy.label).toBe("Read downloaded files");
    expect(agy.command).toBe('python -c "\nprint(1)"');
    expect(toolHeadline(agy)).toEqual({ primary: "Read downloaded files", secondary: null });

    const claude = toolItem("Bash", { command: "npm test", description: "Run unit tests" });
    expect(claude.label).toBe("Run unit tests");
    expect(toolHeadline(claude)).toEqual({ primary: "Run unit tests", secondary: null });
    expect(toolHeadline(claude, true)).toEqual({ primary: "Run unit tests", secondary: null });

    const cmdLineOnly = toolItem("run_command", { CommandLine: "echo hi", toolSummary: "Say hi" });
    expect(cmdLineOnly.command).toBe("echo hi");
    expect(cmdLineOnly.label).toBe("Say hi");
  });

  it("ignores generic titles as label and collapses multi-line commands in toolHeadline", () => {
    const cmd = 'python -c "\nimport os\nprint(1)"';
    for (const generic of ["shell", "Bash", "execute", "tool"]) {
      const item = toolItem("shell", { command: cmd, title: generic });
      expect(item.label).toBeUndefined();
      expect(toolHeadline(item)).toEqual({ primary: "Ran", secondary: 'python -c " import os print(1)"' });
      expect(toolHeadline(item, true)).toEqual({ primary: "Running", secondary: 'python -c " import os print(1)"' });
    }
  });

  it("classifies tools into categories with toolCategory", () => {
    expect(toolCategory({ name: "shell" })).toBe("command");
    expect(toolCategory({ name: "Bash" })).toBe("command");
    expect(toolCategory({ name: "run_command" })).toBe("command");
    expect(toolCategory({ name: "custom_tool", command: "echo ok" })).toBe("command");

    expect(toolCategory({ name: "Read" })).toBe("read");
    expect(toolCategory({ name: "read_file" })).toBe("read");

    expect(toolCategory({ name: "Edit" })).toBe("edit");
    expect(toolCategory({ name: "write_file" })).toBe("edit");

    expect(toolCategory({ name: "grep" })).toBe("search");
    expect(toolCategory({ name: "search" })).toBe("search");

    expect(toolCategory({ name: "browser_open" })).toBe("browser");
    expect(toolCategory({ name: "mcp__octet__browser_open" })).toBe("browser");

    expect(toolCategory({ name: "delegate" })).toBe("agent");
    expect(toolCategory({ name: "mcp__octet__delegate" })).toBe("agent");

    expect(toolCategory({ name: "mystery_tool" })).toBe("other");
  });

  it("formats read, edit, search, and agent headlines with verb and detail", () => {
    const read = toolItem("Read", { file_path: "src/index.ts" });
    expect(toolHeadline(read)).toEqual({ primary: "Read", secondary: "src/index.ts" });
    expect(toolHeadline(read, true)).toEqual({ primary: "Reading", secondary: "src/index.ts" });

    const edit = toolItem("Edit", { file_path: "src/index.ts" });
    expect(toolHeadline(edit)).toEqual({ primary: "Edited", secondary: "src/index.ts" });
    expect(toolHeadline(edit, true)).toEqual({ primary: "Editing", secondary: "src/index.ts" });

    const search = toolItem("grep", { pattern: "toolHeadline" });
    expect(toolHeadline(search)).toEqual({ primary: "Searched", secondary: "toolHeadline" });
    expect(toolHeadline(search, true)).toEqual({ primary: "Searching", secondary: "toolHeadline" });

    const agent = toolItem("delegate", { prompt: "Check the docs" });
    expect(toolHeadline(agent)).toEqual({ primary: "Ran sub-agent", secondary: "Check the docs" });
    expect(toolHeadline(agent, true)).toEqual({ primary: "Running sub-agent", secondary: "Check the docs" });

    const bareAgent = toolItem("mcp__octet__delegate", {});
    expect(toolHeadline(bareAgent)).toEqual({ primary: "Ran sub-agent", secondary: null });
    expect(toolHeadline(bareAgent, true)).toEqual({ primary: "Running sub-agent", secondary: null });
  });

  it("recognizes and formats cross-thread MCP tools across provider namings", () => {
    expect(threadToolName("thread_list")).toBe("thread_list");
    expect(threadToolName("mcp__octet__thread_read")).toBe("thread_read");
    expect(threadToolName("octet.thread_diff")).toBe("thread_diff");
    expect(threadToolName("thread_send (octet MCP Server)")).toBe("thread_send");
    expect(threadToolName("Run mcp_octet_thread_stop?")).toBe("thread_stop");
    expect(threadToolName("browser_open")).toBeNull();

    expect(toolCategory({ name: "mcp__octet__thread_list" })).toBe("search");
    expect(toolCategory({ name: "mcp__octet__thread_read" })).toBe("read");
    expect(toolCategory({ name: "mcp__octet__thread_diff" })).toBe("read");
    expect(toolCategory({ name: "mcp__octet__thread_create" })).toBe("agent");
    expect(toolCategory({ name: "mcp__octet__thread_send" })).toBe("agent");
    expect(toolCategory({ name: "mcp__octet__thread_stop" })).toBe("agent");

    expect(toolHeadline(toolItem("mcp__octet__thread_list", {}))).toEqual({ primary: "Listed threads", secondary: null });
    expect(toolHeadline(toolItem("thread_list", { query: "auth bug" }))).toEqual({
      primary: "Searched threads for “auth bug”",
      secondary: null,
    });
    expect(
      toolHeadline(toolItem("mcp__octet__thread_read", { thread: "t3-context://v1/thread/thread_abcdef12-3456-7890-abcd-ef1234567890" })),
    ).toEqual({
      primary: "Read thread abcdef12",
      secondary: null,
    });
    expect(toolHeadline(toolItem("octet.thread_diff", { thread: "abcdef12" }))).toEqual({
      primary: "Checked diff of thread abcdef12",
      secondary: null,
    });
    expect(toolHeadline(toolItem("thread_create", { title: "Fix login" }))).toEqual({
      primary: "Created thread “Fix login”",
      secondary: null,
    });
    expect(toolHeadline(toolItem("thread_create", { prompt: "Run tests" }))).toEqual({
      primary: "Started a thread",
      secondary: null,
    });
    expect(toolHeadline(toolItem("thread_send", { thread: "abcdef12", message: "hello" }))).toEqual({
      primary: "Messaged thread abcdef12",
      secondary: null,
    });
    expect(toolHeadline(toolItem("Run mcp_octet_thread_stop?", { thread: "abcdef12" }))).toEqual({
      primary: "Stopped thread abcdef12",
      secondary: null,
    });
  });

  it("unwraps legacy Antigravity MCP calls and gateway wrappers and formats Computer Use & tool search headlines", () => {
    // Legacy Antigravity event recorded as `shell` wrapping `tool_call` -> `computer_act`.
    const legacyAct = toolItem("shell", {
      ServerName: "octet",
      ToolName: "tool_call",
      Arguments: {
        name: "computer_act",
        arguments: { action: "key", key: "n", modifiers: ["ctrl"], window: "hwnd:0x1" },
      },
      title: "MCP Tool tool_call",
      description: "MCP Tool tool_call",
    });
    expect(legacyAct.name).toBe("mcp__octet__computer_act");
    expect(toolCategory(legacyAct)).toBe("computer");
    expect(toolHeadline(legacyAct)).toEqual({ primary: "Pressed Ctrl+N", secondary: null });

    // Legacy Antigravity `tool_search` event unwraps and classifies as search.
    const legacySearch = toolItem("shell", {
      ServerName: "octet",
      ToolName: "tool_search",
      Arguments: { query: "computer", limit: 10 },
      title: "MCP Tool tool_search",
      description: "MCP Tool tool_search",
    });
    expect(legacySearch.name).toBe("mcp__octet__tool_search");
    expect(toolCategory(legacySearch)).toBe("search");
    expect(toolHeadline(legacySearch)).toEqual({ primary: "Searched tools for “computer”", secondary: null });

    // Codex/Cursor gateway `octet.tool_call` and `octet-mcp.mcp_call` unwrap cleanly.
    const gwOctet = toolItem("octet.tool_call", {
      name: "computer_wait",
      arguments: { contains: "Google News", seconds: 10, window: "hwnd:0x1" },
    });
    expect(gwOctet.name).toBe("mcp__octet__computer_wait");
    expect(toolHeadline(gwOctet)).toEqual({ primary: "Waited for “Google News”", secondary: null });

    const gwUser = toolItem("mcp__octet-mcp__mcp_call", {
      server: "notes",
      tool: "echo",
      arguments: { text: "hi" },
    });
    expect(gwUser.name).toBe("mcp__notes__echo");

    // Computer Use summaries cover common actions without exposing typed text.
    expect(toolHeadline(toolItem("mcp__octet__computer_windows", {}))).toEqual({
      primary: "Listed desktop windows",
      secondary: null,
    });
    expect(toolHeadline(toolItem("mcp__octet__computer_act", { action: "focus", window: "hwnd:0x1" }))).toEqual({
      primary: "Focused desktop window",
      secondary: null,
    });
    expect(toolHeadline(toolItem("mcp__octet__computer_act", { action: "type", text: "super-secret" }))).toEqual({
      primary: "Typed in desktop window",
      secondary: null,
    });
    expect(
      toolHeadline(toolItem("mcp__octet__computer_launch", { app: "C:\\Program Files\\Mozilla Firefox\\firefox.exe" })),
    ).toEqual({
      primary: "Launched firefox.exe",
      secondary: null,
    });
    expect(toolHeadline(toolItem("mcp__octet__computer_release", {}))).toEqual({
      primary: "Released desktop control",
      secondary: null,
    });
    expect(toolCategory({ name: "mcp__octet__tool_search" })).toBe("search");
    expect(toolCategory({ name: "mcp__octet-mcp__mcp_search" })).toBe("search");
    expect(toolCategory({ name: "octet_find_tools" })).toBe("search");
  });

  it("preserves array references on streaming deltas and no-op batches", () => {
    const base = applyEvents(
      EMPTY,
      stored(
        0,
        { type: "user_message", text: "hi" },
        { type: "turn_started", target: OPUS, account: "a1" },
      ),
    );
    const streamed = applyEvents(
      base,
      passing({ type: "reasoning_delta", text: "think" }, { type: "assistant_delta", text: "hello" }),
    );
    expect(streamed.streaming).toBe("hello");
    expect(streamed.thinking).toBe("think");
    // Unchanged slices keep the exact same references so timeline/work memoization hits during streaming.
    expect(streamed.items).toBe(base.items);
    expect(streamed.workers).toBe(base.workers);
    expect(streamed.pending).toBe(base.pending);
    expect(streamed.times).toBe(base.times);
    expect(streamed.asking).toBe(base.asking);
    expect(streamed.notes).toBe(base.notes);

    // Already-seen stored events return the exact same transcript reference.
    const dup = applyEvents(streamed, stored(0, { type: "user_message", text: "hi" }));
    expect(dup).toBe(streamed);

    // Copy-on-write still leaves `base` untouched when a new item is appended.
    const finished = applyEvents(streamed, stored(2, { type: "assistant_message", text: "hello" }));
    expect(finished.items).not.toBe(base.items);
    expect(base.items).toHaveLength(1);
    expect(finished.items).toHaveLength(2);
  });

  it("clips long output without splitting UTF-16 surrogate pairs", () => {
    const hasLoneSurrogate = (s: string) => /[\uD800-\uDFFF]/.test(s.replace(/[\uD800-\uDBFF][\uDC00-\uDFFF]/g, ""));
    // "🚀" is 2 UTF-16 code units; odd prefix puts a rocket straddling half=5 and tailStart=len-5.
    const input = "a" + "🚀".repeat(12) + "b";
    const out = clipOutput(input, 10);
    expect(out).toContain("characters not shown");
    expect(hasLoneSurrogate(out)).toBe(false);

    // Also test the default 20_000 limit with rockets straddling both cut boundaries.
    const big = "x" + "🚀".repeat(15_000) + "y";
    const bigOut = clipOutput(big);
    expect(bigOut).toContain("characters not shown");
    expect(hasLoneSurrogate(bigOut)).toBe(false);
  });

  it("extracts the first non-empty line without scanning huge strings or splitting surrogates", () => {
    expect(firstNonEmptyLine("")).toBe("");
    expect(firstNonEmptyLine("   \n\t\r\n  ")).toBe("");
    expect(firstNonEmptyLine("\n  \r\n  first real line  \nsecond line\n" + "x".repeat(100_000))).toBe("first real line");
    const longLine = "a".repeat(300) + "\nsecond";
    expect(firstNonEmptyLine(longLine, 50)).toBe("a".repeat(50) + "…");
    // Surrogate pair at cut boundary is not split.
    const rockets = "a" + "🚀".repeat(30);
    const cut = firstNonEmptyLine(rockets, 10);
    expect(/[\uD800-\uDFFF]/.test(cut.replace(/[\uD800-\uDBFF][\uDC00-\uDFFF]/g, ""))).toBe(false);
    expect(cut.endsWith("…")).toBe(true);
  });

  it("finds the key of the last user message (ignoring Octet auto messages)", () => {
    expect(lastUserMessageKey([])).toBeNull();
    const onlyAssistant = applyEvents(EMPTY, stored(1, { type: "assistant_message", text: "hi" }));
    expect(lastUserMessageKey(onlyAssistant.items)).toBeNull();
    const mixed = applyEvents(
      EMPTY,
      stored(
        1,
        { type: "user_message", text: "first" },
        { type: "assistant_message", text: "reply" },
        { type: "user_message", text: "second" },
        { type: "user_message", text: "carry on", by_octet: true },
        { type: "assistant_message", text: "final" },
      ),
    );
    const secondUser = mixed.items.find((item) => item.type === "user" && item.text === "second")!;
    expect(lastUserMessageKey(mixed.items)).toBe(secondUser.key);
  });
});
