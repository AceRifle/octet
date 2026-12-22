import { describe, expect, it } from "vitest";

import { queuedSinceWords } from "./queue";

describe("queuedSinceWords", () => {
  it("returns null for missing or invalid timestamps", () => {
    expect(queuedSinceWords(null)).toBeNull();
    expect(queuedSinceWords(undefined)).toBeNull();
    expect(queuedSinceWords("")).toBeNull();
    expect(queuedSinceWords("not-a-date")).toBeNull();
  });

  it("formats under-1-minute wait without duration suffix", () => {
    const base = new Date(2026, 11, 15, 14, 5, 10).getTime();
    const iso = new Date(base).toISOString();
    expect(queuedSinceWords(iso, base + 25_000)).toBe("Waiting since 14:05");
  });

  it("formats minutes and hours elapsed", () => {
    const base = new Date(2026, 11, 15, 9, 4, 0).getTime();
    const iso = new Date(base).toISOString();
    expect(queuedSinceWords(iso, base + 3 * 60_000)).toBe("Waiting since 09:04 · 3m");
    expect(queuedSinceWords(iso, base + 60 * 60_000)).toBe("Waiting since 09:04 · 1h");
    expect(queuedSinceWords(iso, base + 75 * 60_000)).toBe("Waiting since 09:04 · 1h 15m");
  });

  it("clamps future timestamps to 0 elapsed", () => {
    const base = new Date(2026, 11, 15, 14, 5, 0).getTime();
    const iso = new Date(base).toISOString();
    expect(queuedSinceWords(iso, base - 30_000)).toBe("Waiting since 14:05");
  });
});
