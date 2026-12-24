import { describe, expect, it } from "vitest";
import { formatTokenCount, isClaudeCacheExpired } from "./idlecompact";
import type { ThreadSnapshot } from "./types";

function makeThread(overrides: Partial<ThreadSnapshot["meta"]> = {}, contextUsed = 250_000): ThreadSnapshot {
  return {
    meta: {
      id: "th-1",
      title: "Long Claude thread",
      project_dir: "/proj",
      target: { provider: "claude", model: "claude-sonnet-4" },
      account: null,
      permission: "ask",
      status: "idle",
      archived: false,
      parent: null,
      profile: null,
      agent: null,
      read_only: false,
      created_at: "2026-12-23T08:00:00Z",
      updated_at: "2026-12-23T09:00:00Z",
      last_turn_completed_at: "2026-12-23T09:00:00Z",
      ...overrides,
    },
    queue: [],
    usage: contextUsed > 0 ? { input_tokens: 0, output_tokens: 0, context_used: contextUsed, context_window: 1_000_000 } : null,
  };
}

describe("isClaudeCacheExpired", () => {
  const baseMs = Date.parse("2026-12-23T09:00:00Z");

  it("uses 60-minute TTL for Claude subscription threads", () => {
    const thread = makeThread();
    expect(isClaudeCacheExpired(thread, baseMs + 59 * 60_000)).toEqual({
      expired: false,
      contextUsed: 250_000,
      ttlMinutes: 60,
    });
    expect(isClaudeCacheExpired(thread, baseMs + 60 * 60_000)).toEqual({
      expired: true,
      contextUsed: 250_000,
      ttlMinutes: 60,
    });
  });

  it("uses 5-minute TTL for Anthropic API threads", () => {
    const thread = makeThread({ target: { provider: "anthropic-api", model: "claude-sonnet-4" } }, 200_000);
    expect(isClaudeCacheExpired(thread, baseMs + 4 * 60_000)).toEqual({
      expired: false,
      contextUsed: 200_000,
      ttlMinutes: 5,
    });
    expect(isClaudeCacheExpired(thread, baseMs + 5 * 60_000)).toEqual({
      expired: true,
      contextUsed: 200_000,
      ttlMinutes: 5,
    });
  });

  it("skips threads under 200k tokens", () => {
    const thread = makeThread({}, 199_999);
    expect(isClaudeCacheExpired(thread, baseMs + 120 * 60_000)).toBeNull();
  });

  it("skips non-Claude providers", () => {
    const thread = makeThread({ target: { provider: "codex", model: "gpt-5" } });
    expect(isClaudeCacheExpired(thread, baseMs + 120 * 60_000)).toBeNull();
  });

  it("skips busy, archived, side-question, and missing-timestamp threads", () => {
    expect(isClaudeCacheExpired(makeThread({ status: "running" }), baseMs + 120 * 60_000)).toBeNull();
    expect(isClaudeCacheExpired(makeThread({ status: "waiting_approval" }), baseMs + 120 * 60_000)).toBeNull();
    expect(isClaudeCacheExpired(makeThread({ archived: true }), baseMs + 120 * 60_000)).toBeNull();
    expect(isClaudeCacheExpired(makeThread({ side_of: "parent-1" }), baseMs + 120 * 60_000)).toBeNull();
    expect(isClaudeCacheExpired(makeThread({ last_turn_completed_at: null }), baseMs + 120 * 60_000)).toBeNull();
  });
});

describe("formatTokenCount", () => {
  it("formats thousands and millions cleanly", () => {
    expect(formatTokenCount(245_000)).toBe("245k");
    expect(formatTokenCount(1_000_000)).toBe("1M");
    expect(formatTokenCount(1_250_000)).toBe("1.3M");
  });
});
