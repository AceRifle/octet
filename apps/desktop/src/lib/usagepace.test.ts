import { describe, expect, it } from "vitest";

import type { Account, RateWindow } from "./types";
import { paceInfo, weekResetTimeline, windowDurationMs } from "./usagepace";

const HOUR = 3600 * 1000;
const DAY = 24 * HOUR;

function account(overrides: Partial<Account> = {}): Account {
  return {
    id: "acc-1",
    provider: "claude",
    label: "Work",
    kind: "subscription",
    identity: null,
    paused: false,
    exhausted_until: null,
    created_at: "2026-12-01T00:00:00Z",
    usage: [],
    ...overrides,
  };
}

describe("windowDurationMs", () => {
  it("recognizes 5-hour and weekly window names", () => {
    expect(windowDurationMs("5 hour")).toBe(5 * HOUR);
    expect(windowDurationMs("5h")).toBe(5 * HOUR);
    expect(windowDurationMs("five hour")).toBe(5 * HOUR);
    expect(windowDurationMs("5 hour (other models)")).toBe(5 * HOUR);
    expect(windowDurationMs("weekly")).toBe(7 * DAY);
    expect(windowDurationMs("7d")).toBe(7 * DAY);
    expect(windowDurationMs("7 day")).toBe(7 * DAY);
    expect(windowDurationMs("week")).toBe(7 * DAY);
    expect(windowDurationMs("monthly")).toBeNull();
  });
});

describe("paceInfo", () => {
  const now = new Date(2026, 11, 15, 12, 0, 0).getTime();

  it("returns null when used_percent is missing, 0, or 100", () => {
    const reset = new Date(now + 3 * HOUR).toISOString();
    expect(paceInfo({ name: "5 hour", used_percent: null, resets_at: reset }, now)).toBeNull();
    expect(paceInfo({ name: "5 hour", used_percent: 0, resets_at: reset }, now)).toBeNull();
    expect(paceInfo({ name: "5 hour", used_percent: 100, resets_at: reset }, now)).toBeNull();
  });

  it("returns null when resets_at is missing, past, or less than 5% elapsed", () => {
    expect(paceInfo({ name: "5 hour", used_percent: 40, resets_at: null }, now)).toBeNull();
    expect(paceInfo({ name: "5 hour", used_percent: 40, resets_at: new Date(now - 1000).toISOString() }, now)).toBeNull();
    // 5h window = 300m; 5% = 15m. Only 10m elapsed -> 4h50m remaining -> null.
    const almostFullRemaining = new Date(now + 5 * HOUR - 10 * 60 * 1000).toISOString();
    expect(paceInfo({ name: "5 hour", used_percent: 20, resets_at: almostFullRemaining }, now)).toBeNull();
  });

  it("warns when current burn rate will exhaust the window before reset", () => {
    // 5h window, 2h elapsed (3h remaining), 60% used -> 30%/hr -> 40% left lasts ~1h20m (< 3h)
    const win: RateWindow = {
      name: "5 hour",
      used_percent: 60,
      resets_at: new Date(now + 3 * HOUR).toISOString(),
    };
    const info = paceInfo(win, now);
    expect(info).not.toBeNull();
    expect(info!.warns).toBe(true);
    expect(info!.text).toMatch(/^At this rate it runs out at \d{2}:\d{2}$/);
  });

  it("reports on pace when burn rate lasts until reset", () => {
    // 5h window, 3h elapsed (2h remaining), 40% used -> 13.3%/hr -> 60% left lasts 4.5h (> 2h)
    const win: RateWindow = {
      name: "5 hour",
      used_percent: 40,
      resets_at: new Date(now + 2 * HOUR).toISOString(),
    };
    const info = paceInfo(win, now);
    expect(info).toEqual({ text: "On pace — lasts until reset", warns: false });
  });
});

describe("weekResetTimeline", () => {
  const now = new Date(2026, 11, 15, 10, 0, 0).getTime();

  it("builds 7 local days starting with Today and Tomorrow and collects upcoming resets sorted chronologically", () => {
    const todayLater = new Date(2026, 11, 15, 14, 30, 0).toISOString();
    const todayEarlier = new Date(2026, 11, 15, 11, 15, 0).toISOString();
    const tomorrow = new Date(2026, 11, 16, 9, 0, 0).toISOString();
    const past = new Date(2026, 11, 15, 8, 0, 0).toISOString();
    const farFuture = new Date(2026, 11, 25, 10, 0, 0).toISOString();

    const days = weekResetTimeline(
      [
        account({
          id: "a1",
          label: "Personal",
          provider: "claude",
          usage: [
            { name: "5 hour", used_percent: 50, resets_at: todayLater },
            { name: "weekly", used_percent: 20, resets_at: tomorrow },
            { name: "past", used_percent: 90, resets_at: past },
            { name: "far", used_percent: 10, resets_at: farFuture },
          ],
        }),
        account({
          id: "a2",
          label: "Codex",
          provider: "codex",
          usage: [{ name: "5 hour", used_percent: 30, resets_at: todayEarlier }],
        }),
        account({
          id: "a3",
          label: "Paused",
          provider: "claude",
          paused: true,
          usage: [{ name: "5 hour", used_percent: 30, resets_at: todayLater }],
        }),
      ],
      now,
    );

    expect(days).toHaveLength(7);
    expect(days[0]!.label).toBe("Today");
    expect(days[1]!.label).toBe("Tomorrow");
    expect(days[0]!.events.map((e) => e.accountId)).toEqual(["a2", "a1"]);
    expect(days[1]!.events.map((e) => e.accountId)).toEqual(["a1"]);
    // Paused account, past resets, and resets beyond 7 days are excluded.
    const allIds = days.flatMap((d) => d.events.map((e) => e.accountId));
    expect(allIds).not.toContain("a3");
    expect(allIds).toHaveLength(3);
  });
});
