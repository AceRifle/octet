// Pace projection for rate-limit windows ("At this rate it runs out at ...")
// and a 7-day timeline of upcoming account limit resets.

import type { Account, RateWindow } from "./types";

const HOUR_MS = 3600 * 1000;
const DAY_MS = 24 * HOUR_MS;
const WEEK_MS = 7 * DAY_MS;
const TWENTY_HOURS_MS = 20 * HOUR_MS;

const WEEKDAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"] as const;

export interface PaceInfo {
  text: string;
  warns: boolean;
}

export interface ResetEvent {
  accountId: string;
  accountLabel: string;
  provider: string;
  windowName: string;
  resetsAt: number;
  timeLabel: string;
}

export interface ResetDay {
  dayKey: string;
  label: string;
  events: ResetEvent[];
}

function pad2(n: number): string {
  return n < 10 ? `0${n}` : `${n}`;
}

function formatClock(ms: number): string {
  const date = new Date(ms);
  return `${pad2(date.getHours())}:${pad2(date.getMinutes())}`;
}

function formatExhaustionTime(ms: number, now: number): string {
  const clock = formatClock(ms);
  if (ms - now <= TWENTY_HOURS_MS) return clock;
  const date = new Date(ms);
  return `${WEEKDAYS[date.getDay()]} ${clock}`;
}

function localDayKey(date: Date): string {
  return `${date.getFullYear()}-${pad2(date.getMonth() + 1)}-${pad2(date.getDate())}`;
}

/** Recognize 5-hour and weekly rate-limit window durations from their display names. */
export function windowDurationMs(name: string): number | null {
  const normalized = name.trim().toLowerCase();
  if (/\b(5\s*h|5\s*hour|five\s*hour)\b/.test(normalized)) return 5 * HOUR_MS;
  if (/\b(weekly|week|7\s*d|7\s*day)\b/.test(normalized)) return WEEK_MS;
  return null;
}

/**
 * Estimate whether a rate-limit window will last until its reset at the current
 * average burn rate, or project when it will run out.
 */
export function paceInfo(window: RateWindow, now = Date.now()): PaceInfo | null {
  const used = window.used_percent;
  if (used === null || !Number.isFinite(used) || used <= 0 || used >= 100) return null;
  if (window.resets_at === null) return null;
  const resetsAt = Date.parse(window.resets_at);
  if (!Number.isFinite(resetsAt) || resetsAt <= now) return null;
  const duration = windowDurationMs(window.name);
  if (duration === null) return null;
  const remainingMs = resetsAt - now;
  const elapsedMs = duration - remainingMs;
  if (elapsedMs < duration * 0.05) return null;
  const rate = used / elapsedMs;
  if (!Number.isFinite(rate) || rate <= 0) return null;
  const exhaustsAt = now + (100 - used) / rate;
  if (exhaustsAt < resetsAt) {
    return { text: `At this rate it runs out at ${formatExhaustionTime(exhaustsAt, now)}`, warns: true };
  }
  return { text: "On pace — lasts until reset", warns: false };
}

/**
 * Build the next 7 local calendar days (starting today) with all upcoming
 * non-paused account limit resets within `[now, now + 7d]`, sorted chronologically.
 */
export function weekResetTimeline(accounts: readonly Account[], now = Date.now()): ResetDay[] {
  const start = new Date(now);
  start.setHours(0, 0, 0, 0);
  const days: ResetDay[] = [];
  const byKey = new Map<string, ResetDay>();

  for (let offset = 0; offset < 7; offset += 1) {
    const date = new Date(start.getFullYear(), start.getMonth(), start.getDate() + offset);
    const dayKey = localDayKey(date);
    const label = offset === 0 ? "Today" : offset === 1 ? "Tomorrow" : WEEKDAYS[date.getDay()]!;
    const day: ResetDay = { dayKey, label, events: [] };
    days.push(day);
    byKey.set(dayKey, day);
  }

  const endMs = now + WEEK_MS;
  for (const account of accounts) {
    if (account.paused) continue;
    for (const window of account.usage) {
      if (window.resets_at === null) continue;
      const resetsAt = Date.parse(window.resets_at);
      if (!Number.isFinite(resetsAt) || resetsAt < now || resetsAt > endMs) continue;
      const key = localDayKey(new Date(resetsAt));
      const day = byKey.get(key);
      if (!day) continue;
      day.events.push({
        accountId: account.id,
        accountLabel: account.label,
        provider: account.provider,
        windowName: window.name,
        resetsAt,
        timeLabel: formatClock(resetsAt),
      });
    }
  }

  for (const day of days) {
    day.events.sort((a, b) => a.resetsAt - b.resetsAt);
  }
  return days;
}
