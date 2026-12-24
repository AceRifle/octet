import type { AlertPrefs, Settings } from "./types";

/** Capability name announced by engines that support alert controls. */
export const ALERT_CONTROLS = "alert_controls";

/** Default alert preferences when an engine or settings object omits them. */
export const DEFAULT_ALERT_PREFS: AlertPrefs = {
  finished: true,
  approval: true,
  failed: true,
  out_of_usage: true,
  quiet_at_desktop: true,
};

/** Resolve effective alert preferences, filling in defaults for older engines. */
export function alertPrefsOf(settings: Pick<Settings, "alert_prefs"> | null | undefined): AlertPrefs {
  const raw = settings?.alert_prefs;
  return {
    finished: raw?.finished ?? DEFAULT_ALERT_PREFS.finished,
    approval: raw?.approval ?? DEFAULT_ALERT_PREFS.approval,
    failed: raw?.failed ?? DEFAULT_ALERT_PREFS.failed,
    out_of_usage: raw?.out_of_usage ?? DEFAULT_ALERT_PREFS.out_of_usage,
    quiet_at_desktop: raw?.quiet_at_desktop ?? DEFAULT_ALERT_PREFS.quiet_at_desktop,
  };
}

export type AlertPreset = "all" | "needs_you" | "off";
export type AlertPresetState = AlertPreset | "custom";

/** Which one-click preset matches the current notification settings. */
export function alertPresetOf(notifications: boolean, prefs: AlertPrefs): AlertPresetState {
  if (!notifications) return "off";
  if (prefs.finished && prefs.approval && prefs.failed && prefs.out_of_usage) return "all";
  if (!prefs.finished && prefs.approval && prefs.failed && prefs.out_of_usage) return "needs_you";
  return "custom";
}

/** Patch to apply a one-click notification preset (preserving `quiet_at_desktop`). */
export function applyAlertPreset(preset: AlertPreset): {
  notifications: boolean;
  alert_prefs?: Partial<AlertPrefs>;
} {
  if (preset === "off") return { notifications: false };
  if (preset === "needs_you") {
    return {
      notifications: true,
      alert_prefs: { finished: false, approval: true, failed: true, out_of_usage: true },
    };
  }
  return {
    notifications: true,
    alert_prefs: { finished: true, approval: true, failed: true, out_of_usage: true },
  };
}

/**
 * Create a throttled desktop-presence reporter: calls `send()` at most once
 * per `intervalMs` while `!isHidden()`.
 */
export function createDesktopActiveThrottle({
  intervalMs = 30_000,
  now = () => Date.now(),
  isHidden,
  send,
}: {
  intervalMs?: number;
  now?: () => number;
  isHidden: () => boolean;
  send: () => void;
}): () => void {
  let lastSentAt: number | null = null;
  return () => {
    if (isHidden()) return;
    const current = now();
    if (lastSentAt !== null && current - lastSentAt < intervalMs) return;
    lastSentAt = current;
    send();
  };
}
