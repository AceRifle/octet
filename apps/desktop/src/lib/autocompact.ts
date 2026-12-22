// Auto-compact at chosen context fullness (`octet-core`: `auto_compact`,
// `Settings::auto_compact_percent`, `Settings::auto_compact_by_provider`).
// Settings UI wording lives in `settingstexts.ts`; this module holds pure
// threshold resolution and patch helpers.

import { AUTO_COMPACT_TEXTS } from "./settingstexts";
import type { Settings } from "./types";

/** The capability an engine lists when it supports automatic compaction. */
export const AUTO_COMPACT = "auto_compact";

/** Threshold choices offered in Settings (engine accepts 50..=95). */
export const AUTO_COMPACT_PERCENTS = [70, 75, 80, 85, 90] as const;

type AutoCompactSettings = Pick<Settings, "auto_compact_percent" | "auto_compact_by_provider">;

/** Effective auto-compact threshold for `provider` (`null` when off). */
export function autoCompactFor(settings: AutoCompactSettings | null, provider: string): number | null {
  if (settings === null) return null;
  const overrides = settings.auto_compact_by_provider;
  if (overrides !== undefined && Object.prototype.hasOwnProperty.call(overrides, provider)) {
    const val = overrides[provider];
    return typeof val === "number" ? val : null;
  }
  return typeof settings.auto_compact_percent === "number" ? settings.auto_compact_percent : null;
}

/** Value for the global threshold `<select>`: `"off"` or a percent string. */
export function globalAutoCompactValue(settings: Pick<Settings, "auto_compact_percent"> | null): string {
  const val = settings?.auto_compact_percent;
  return typeof val === "number" ? String(val) : "off";
}

/** Value for a per-program override `<select>`: `"default"`, `"off"`, or a percent string. */
export function providerAutoCompactValue(
  settings: Pick<Settings, "auto_compact_by_provider"> | null,
  provider: string,
): string {
  const overrides = settings?.auto_compact_by_provider;
  if (overrides === undefined || !Object.prototype.hasOwnProperty.call(overrides, provider)) {
    return "default";
  }
  const val = overrides[provider];
  return typeof val === "number" ? String(val) : "off";
}

/** Settings patch for changing the global auto-compact selector. */
export function withGlobalAutoCompact(value: string): Partial<Settings> {
  if (value === "off") return { auto_compact_percent: null };
  const parsed = Number(value);
  return { auto_compact_percent: Number.isFinite(parsed) ? parsed : null };
}

/** Settings patch for changing a single provider's auto-compact override. */
export function withProviderAutoCompact(
  settings: Pick<Settings, "auto_compact_by_provider"> | null,
  provider: string,
  value: string,
): Partial<Settings> {
  const next: Record<string, number | null> = { ...(settings?.auto_compact_by_provider ?? {}) };
  if (value === "default") {
    delete next[provider];
  } else if (value === "off") {
    next[provider] = null;
  } else {
    const parsed = Number(value);
    if (Number.isFinite(parsed)) next[provider] = parsed;
  }
  return { auto_compact_by_provider: next };
}

/** Human-readable label for a resolved threshold (`null` -> `"Off"`, `80` -> `"80%"`). */
export function autoCompactLabel(percent: number | null): string {
  return percent === null ? AUTO_COMPACT_TEXTS.off : AUTO_COMPACT_TEXTS.percent(percent);
}
