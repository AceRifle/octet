import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { escapeGoesBack } from "../components/Back";
import {
  addToUnsent,
  boxes,
  deleteUnsent,
  flushUnsent,
  getUnsentEntry,
  hydrateUnsent,
  mergeDraft,
  moveUnsent,
  setUnsent,
  UNSENT_STORAGE_KEY,
  unsent,
} from "./unsent";

function memoryStorage(): Storage {
  const data = new Map<string, string>();
  return {
    get length() {
      return data.size;
    },
    clear: () => data.clear(),
    getItem: (key: string) => data.get(key) ?? null,
    key: (index: number) => [...data.keys()][index] ?? null,
    removeItem: (key: string) => {
      data.delete(key);
    },
    setItem: (key: string, value: string) => {
      data.set(key, value);
    },
  };
}

describe("unsent draft persistence", () => {
  const originalStorage = globalThis.localStorage;

  beforeEach(() => {
    vi.useFakeTimers();
    Object.defineProperty(globalThis, "localStorage", {
      value: memoryStorage(),
      configurable: true,
      writable: true,
    });
    unsent.clear();
  });

  afterEach(() => {
    vi.useRealTimers();
    Object.defineProperty(globalThis, "localStorage", {
      value: originalStorage,
      configurable: true,
      writable: true,
    });
  });

  it("persists drafts to localStorage and restores them on hydrate after reload", () => {
    setUnsent("thread-1", "half finished message");
    addToUnsent("thread-2", "second draft");
    flushUnsent();

    const raw = globalThis.localStorage.getItem(UNSENT_STORAGE_KEY);
    expect(raw).not.toBeNull();
    expect(JSON.parse(raw!)).toEqual({
      "thread-1": { text: "half finished message", updatedAt: expect.any(Number) },
      "thread-2": { text: "second draft", updatedAt: expect.any(Number) },
    });

    // Simulate reload/update wiping in-memory Map.
    unsent.clear();
    expect(unsent.size).toBe(0);

    hydrateUnsent();
    expect(unsent.get("thread-1")).toBe("half finished message");
    expect(unsent.get("thread-2")).toBe("second draft");
  });

  it("debounces persistence and removes empty or deleted drafts", () => {
    setUnsent("thread-1", "draft");
    expect(globalThis.localStorage.getItem(UNSENT_STORAGE_KEY)).toBeNull();

    vi.advanceTimersByTime(300);
    expect(JSON.parse(globalThis.localStorage.getItem(UNSENT_STORAGE_KEY)!)).toEqual({
      "thread-1": { text: "draft", updatedAt: expect.any(Number) },
    });

    deleteUnsent("thread-1");
    flushUnsent();
    expect(globalThis.localStorage.getItem(UNSENT_STORAGE_KEY)).toBeNull();
  });

  it("moves a draft from new thread to created thread and notifies listeners", () => {
    const notified: string[] = [];
    const listener = (key: string) => notified.push(key);
    boxes.add(listener);
    try {
      setUnsent("new", "first message");
      moveUnsent("new", "thread-created");
      flushUnsent();

      expect(unsent.has("new")).toBe(false);
      expect(unsent.get("thread-created")).toBe("first message");
      expect(notified).toContain("new");
      expect(notified).toContain("thread-created");
      expect(JSON.parse(globalThis.localStorage.getItem(UNSENT_STORAGE_KEY)!)).toEqual({
        "thread-created": { text: "first message", updatedAt: expect.any(Number) },
      });
    } finally {
      boxes.delete(listener);
    }
  });

  it("bounds stored drafts to 200 threads and 128 KiB total", () => {
    for (let i = 0; i < 220; i++) {
      setUnsent(`t-${i}`, `draft-${i}`);
    }
    flushUnsent();
    const parsedCount = Object.keys(JSON.parse(globalThis.localStorage.getItem(UNSENT_STORAGE_KEY)!)).length;
    expect(parsedCount).toBeLessThanOrEqual(200);

    unsent.clear();
    const big = "a".repeat(20_000);
    for (let i = 0; i < 10; i++) {
      setUnsent(`big-${i}`, big);
    }
    flushUnsent();
    const raw = globalThis.localStorage.getItem(UNSENT_STORAGE_KEY) ?? "";
    expect(raw.length).toBeLessThanOrEqual(128 * 1024);
  });

  it("does not throw if localStorage throws", () => {
    Object.defineProperty(globalThis, "localStorage", {
      value: {
        getItem: () => {
          throw new Error("denied");
        },
        setItem: () => {
          throw new Error("quota");
        },
        removeItem: () => {
          throw new Error("denied");
        },
      },
      configurable: true,
      writable: true,
    });
    expect(() => setUnsent("t1", "hello")).not.toThrow();
    expect(() => flushUnsent()).not.toThrow();
    expect(() => hydrateUnsent()).not.toThrow();
  });

  it("hydrates legacy plain-string localStorage values cleanly", () => {
    globalThis.localStorage.setItem(
      UNSENT_STORAGE_KEY,
      JSON.stringify({
        "legacy-1": "old plain string draft",
        "modern-1": { text: "timestamped draft", updatedAt: 1_700_000_000_000 },
      }),
    );

    hydrateUnsent();
    expect(unsent.get("legacy-1")).toBe("old plain string draft");
    expect(getUnsentEntry("legacy-1")).toEqual({ text: "old plain string draft", updatedAt: 0 });
    expect(unsent.get("modern-1")).toBe("timestamped draft");
    expect(getUnsentEntry("modern-1")).toEqual({ text: "timestamped draft", updatedAt: 1_700_000_000_000 });
  });
});

describe("mergeDraft (newest timestamp wins)", () => {
  it("takes remote when remote timestamp is newer than local", () => {
    const res = mergeDraft(
      { text: "local old", updatedAt: 1000 },
      { text: "remote newer", updated_at: new Date(2000).toISOString() },
    );
    expect(res).toEqual({
      entry: { text: "remote newer", updatedAt: 2000 },
      source: "remote",
    });
  });

  it("keeps local when local timestamp is newer than remote", () => {
    const res = mergeDraft(
      { text: "local newer", updatedAt: 3000 },
      { text: "remote older", updated_at: new Date(2000).toISOString() },
    );
    expect(res).toEqual({
      entry: { text: "local newer", updatedAt: 3000 },
      source: "local",
    });
  });

  it("keeps local offline draft when remote snapshot has no draft (null)", () => {
    const res = mergeDraft({ text: "offline typing", updatedAt: 5000 }, null);
    expect(res).toEqual({
      entry: { text: "offline typing", updatedAt: 5000 },
      source: "local",
    });
  });

  it("clears local draft when remote empty draft has a newer timestamp", () => {
    const res = mergeDraft(
      { text: "stale local", updatedAt: 1000 },
      { text: "", updated_at: new Date(2000).toISOString() },
    );
    expect(res).toEqual({
      entry: null,
      source: "remote",
    });
  });

  it("does not clear local draft when remote empty draft is older than local", () => {
    const res = mergeDraft(
      { text: "fresh local", updatedAt: 3000 },
      { text: "", updated_at: new Date(2000).toISOString() },
    );
    expect(res).toEqual({
      entry: { text: "fresh local", updatedAt: 3000 },
      source: "local",
    });
  });

  it("returns same when text matches", () => {
    const res = mergeDraft(
      { text: "same text", updatedAt: 1000 },
      { text: "same text", updated_at: new Date(2000).toISOString() },
    );
    expect(res).toEqual({
      entry: { text: "same text", updatedAt: 2000 },
      source: "same",
    });
  });
});

describe("escapeGoesBack", () => {
  it("returns false when target is an HTMLTextAreaElement", () => {
    const origTextArea = (globalThis as { HTMLTextAreaElement?: unknown }).HTMLTextAreaElement;
    const origInput = (globalThis as { HTMLInputElement?: unknown }).HTMLInputElement;
    const origHtmlElement = (globalThis as { HTMLElement?: unknown }).HTMLElement;
    class FakeHTMLElement {
      isContentEditable = false;
    }
    class FakeInput extends FakeHTMLElement {}
    class FakeTextArea extends FakeHTMLElement {}
    (globalThis as { HTMLElement?: unknown }).HTMLElement = FakeHTMLElement;
    (globalThis as { HTMLInputElement?: unknown }).HTMLInputElement = FakeInput;
    (globalThis as { HTMLTextAreaElement?: unknown }).HTMLTextAreaElement = FakeTextArea;
    try {
      const textarea = new FakeTextArea();
      const event = { key: "Escape", defaultPrevented: false, target: textarea } as unknown as KeyboardEvent;
      expect(escapeGoesBack(event)).toBe(false);

      const editable = new FakeHTMLElement();
      editable.isContentEditable = true;
      const editableEvent = { key: "Escape", defaultPrevented: false, target: editable } as unknown as KeyboardEvent;
      expect(escapeGoesBack(editableEvent)).toBe(false);

      const plain = new FakeHTMLElement();
      const plainEvent = { key: "Escape", defaultPrevented: false, target: plain } as unknown as KeyboardEvent;
      expect(escapeGoesBack(plainEvent)).toBe(true);
    } finally {
      (globalThis as { HTMLTextAreaElement?: unknown }).HTMLTextAreaElement = origTextArea;
      (globalThis as { HTMLInputElement?: unknown }).HTMLInputElement = origInput;
      (globalThis as { HTMLElement?: unknown }).HTMLElement = origHtmlElement;
    }
  });
});
