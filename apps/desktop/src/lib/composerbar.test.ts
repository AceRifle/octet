import { describe, expect, it } from "vitest";

import {
  BRING_BACK,
  DICTATION_LANGUAGE,
  footerParts,
  FREE_MEMORY,
  FREE_MEMORY_ABOUT,
  MORE_LANGUAGES,
  overflowEntries,
  permissionChip,
  PLACEHOLDER_NEW,
  PLACEHOLDER_NO_ACCOUNT,
  PLACEHOLDER_QUEUE,
  PLACEHOLDER_THREAD,
  placeholderFor,
  PUT_MESSAGE_ASIDE,
  sendDoes,
  sendTitle,
  type FooterState,
  type OverflowState,
} from "./composerbar";
import { WAIT_FOR_AI } from "./format";

const IDLE: FooterState = {
  thread: true,
  busy: false,
  hasText: true,
  attachments: 0,
  reading: false,
  noAccount: false,
  takesFiles: true,
  canVoice: true,
  away: null,
  notThere: null,
  sending: false,
  preparing: false,
  connected: true,
  enterSteers: false,
  permission: "ask",
  readOnly: false,
  permissionInStrip: false,
};

const shown = (state: FooterState) => {
  const parts = footerParts(state);
  return Object.entries(parts)
    .filter(([, value]) => value !== false && value !== null)
    .map(([name]) => name);
};

describe("the footer", () => {
  it("idle: attach, the model, the menu, dictation and Send; no chip for the usual mode", () => {
    expect(shown(IDLE)).toEqual(["attach", "model", "overflow", "mic", "send"]);
    expect(footerParts(IDLE).send).toEqual({
      does: "send",
      label: "Submit message",
      title: "Send (Enter)",
      disabled: false,
    });
  });

  it("has nothing to send with an empty box", () => {
    expect(footerParts({ ...IDLE, hasText: false }).send?.disabled).toBe(true);
    expect(footerParts({ ...IDLE, hasText: false, attachments: 2 }).send).toMatchObject({
      disabled: true,
      title: "Write a message to go with the files",
    });
  });

  it("shows the permission chip only for a mode that is not the usual one, and for Read-only", () => {
    expect(shown({ ...IDLE, permission: "full_auto" })).toContain("permission");
    expect(shown({ ...IDLE, permission: "plan" })).toContain("permission");
    expect(shown({ ...IDLE, readOnly: true })).toContain("permission");
    expect(shown(IDLE)).not.toContain("permission");
  });

  it("has no chip while the strip under the box has the permission, and has it back when it does not", () => {
    for (const state of [{ permission: "full_auto" as const }, { permission: "plan" as const }, { readOnly: true }]) {
      expect(shown({ ...IDLE, ...state, permissionInStrip: true })).not.toContain("permission");
      expect(shown({ ...IDLE, ...state, permissionInStrip: false })).toContain("permission");
    }
  });

  it("working with nothing typed: Stop alone, as T3 Code has it", () => {
    expect(shown({ ...IDLE, busy: true, hasText: false })).toEqual(["attach", "model", "overflow", "mic", "stop"]);
  });

  it("working with a message typed: Stop, and Send becomes Queue message", () => {
    const parts = footerParts({ ...IDLE, busy: true });
    expect(parts.stop).toBe(true);
    expect(parts.send).toEqual({
      does: "queue",
      label: "Queue message",
      title: "Click to queue, Ctrl-click or Ctrl+Enter to steer",
      disabled: false,
    });
  });

  it("with Enter steering, a click steers and a Ctrl-click queues", () => {
    const parts = footerParts({ ...IDLE, busy: true, enterSteers: true });
    expect(parts.send).toMatchObject({
      does: "steer",
      label: "Steer message",
      title: "Click to steer, Ctrl-click or Ctrl+Enter to queue",
    });
  });

  it("no account at all: the way to Settings, and a Send that cannot be used", () => {
    const parts = footerParts({ ...IDLE, noAccount: true });
    expect(shown({ ...IDLE, noAccount: true })).toEqual(["send", "openSettings"]);
    expect(parts.send).toMatchObject({ disabled: true, title: PLACEHOLDER_NO_ACCOUNT });
  });

  it("another computer away: Send says why it cannot go", () => {
    const away = "Server is off. The message goes when it is back.";
    expect(footerParts({ ...IDLE, away, connected: false }).send).toMatchObject({ disabled: true, title: away });
    const notThere = "The files are still on their way to Server.";
    expect(footerParts({ ...IDLE, notThere }).send).toMatchObject({ disabled: true, title: notThere });
  });

  it("another computer that takes no files: no attach button", () => {
    expect(shown({ ...IDLE, takesFiles: false })).not.toContain("attach");
  });

  it("a look-only copy: nothing that would change the thread", () => {
    expect(shown({ ...IDLE, reading: true, busy: false })).toEqual(["send"]);
    expect(shown({ ...IDLE, reading: true, permission: "full_auto" })).not.toContain("permission");
  });

  it("says what a click does, and what a Ctrl-click does", () => {
    expect(sendDoes(false, false, true)).toBe("send");
    expect([sendDoes(true, false, false), sendDoes(true, false, true)]).toEqual(["queue", "steer"]);
    expect([sendDoes(true, true, false), sendDoes(true, true, true)]).toEqual(["steer", "queue"]);
    expect(sendTitle(false, true)).toBe("Send (Enter)");
  });
});

describe("the placeholder", () => {
  it("in T3 Code's shape, for a thread, a new thread, the queue and no account", () => {
    expect(placeholderFor({ newThread: false, busy: false, noAccount: false })).toBe(PLACEHOLDER_THREAD);
    expect(PLACEHOLDER_THREAD).toBe("Ask anything. / skills and commands");
    expect(placeholderFor({ newThread: true, busy: false, noAccount: false })).toBe(PLACEHOLDER_NEW);
    expect(placeholderFor({ newThread: false, busy: true, noAccount: false })).toBe(PLACEHOLDER_QUEUE);
    expect(placeholderFor({ newThread: true, busy: false, noAccount: true })).toBe("Connect an account in Settings to send a message");
  });
});

describe("the permission chip", () => {
  it("names the mode and says what it means", () => {
    expect(permissionChip("full_auto", false)).toEqual({ label: "Full auto", title: "Permissions: Full auto. No questions asked" });
    expect(permissionChip("ask", true).label).toBe("Read-only");
  });
});

describe("the … menu", () => {
  const MENU: OverflowState = {
    thread: true,
    busy: false,
    boxHas: true,
    aside: false,
    percent: 72,
    canVoice: true,
    languages: [
      { code: "en", label: "English" },
      { code: null, label: "Different languages" },
    ],
    language: "en",
    keyHints: true,
  };

  it("puts the message aside (Ctrl+Shift+S), frees up memory with its fill, and has the dictation language", () => {
    expect(overflowEntries(MENU)).toEqual([
      { kind: "aside", label: PUT_MESSAGE_ASIDE, shortcut: "Ctrl+Shift+S", disabled: false, title: expect.any(String) },
      { kind: "compact", label: FREE_MEMORY, detail: "72% full", disabled: false, title: FREE_MEMORY_ABOUT },
      {
        kind: "languages",
        label: DICTATION_LANGUAGE,
        choices: [
          { code: "en", label: "English", selected: true },
          { code: null, label: "Different languages", selected: false },
        ],
        more: MORE_LANGUAGES,
      },
    ]);
  });

  it("brings back the message put aside", () => {
    expect(overflowEntries({ ...MENU, aside: true, boxHas: false })[0]).toMatchObject({ label: BRING_BACK, disabled: false });
    expect(overflowEntries({ ...MENU, boxHas: false })[0]).toMatchObject({ label: PUT_MESSAGE_ASIDE, disabled: true });
  });

  it("waits for the AI before freeing up memory, and says no key on a phone", () => {
    const entries = overflowEntries({ ...MENU, busy: true, percent: null, keyHints: false });
    expect(entries[0]).toMatchObject({ shortcut: "" });
    expect(entries[1]).toMatchObject({ detail: null, disabled: true, title: WAIT_FOR_AI });
  });

  it("a new thread has no memory to free, and no dictation means no language", () => {
    expect(overflowEntries({ ...MENU, thread: false, canVoice: false }).map((entry) => entry.kind)).toEqual(["aside"]);
  });
});
