import { describe, expect, it, vi } from "vitest";

import {
  alertPrefsOf,
  alertPresetOf,
  applyAlertPreset,
  createDesktopActiveThrottle,
  DEFAULT_ALERT_PREFS,
} from "./alertcontrols";
import { threadMenu, type ThreadFacts } from "./threadmenu";

const BASE_FACTS: ThreadFacts = {
  archived: false,
  topLevel: true,
  pinned: false,
  muted: false,
  alertControls: true,
  busy: false,
  change: true,
  copyRead: false,
  opens: true,
  atComputer: true,
  saving: false,
  canContinue: false,
  clears: true,
  noProject: false,
  pullRequest: false,
  branch: false,
  deletes: true,
};

describe("alertPrefsOf", () => {
  it("defaults all alert preferences to true when absent or partial", () => {
    expect(DEFAULT_ALERT_PREFS).toEqual({
      finished: true,
      approval: true,
      failed: true,
      out_of_usage: true,
      quiet_at_desktop: true,
    });
    expect(alertPrefsOf(null)).toEqual(DEFAULT_ALERT_PREFS);
    expect(alertPrefsOf({ alert_prefs: undefined })).toEqual(DEFAULT_ALERT_PREFS);
    expect(alertPrefsOf({ alert_prefs: { finished: false, quiet_at_desktop: false } })).toEqual({
      finished: false,
      approval: true,
      failed: true,
      out_of_usage: true,
      quiet_at_desktop: false,
    });
  });
});

describe("alertPresetOf & applyAlertPreset", () => {
  it("identifies all, needs_you, off, and custom presets", () => {
    expect(alertPresetOf(true, DEFAULT_ALERT_PREFS)).toBe("all");
    expect(alertPresetOf(true, { ...DEFAULT_ALERT_PREFS, quiet_at_desktop: false })).toBe("all");
    expect(alertPresetOf(true, { ...DEFAULT_ALERT_PREFS, finished: false })).toBe("needs_you");
    expect(alertPresetOf(false, DEFAULT_ALERT_PREFS)).toBe("off");
    expect(alertPresetOf(false, { ...DEFAULT_ALERT_PREFS, approval: false })).toBe("off");
    expect(alertPresetOf(true, { ...DEFAULT_ALERT_PREFS, approval: false })).toBe("custom");
    expect(alertPresetOf(true, { ...DEFAULT_ALERT_PREFS, finished: false, failed: false })).toBe("custom");
  });

  it("applies presets without clobbering quiet_at_desktop", () => {
    const allPatch = applyAlertPreset("all");
    expect(allPatch).toEqual({
      notifications: true,
      alert_prefs: { finished: true, approval: true, failed: true, out_of_usage: true },
    });
    expect("quiet_at_desktop" in (allPatch.alert_prefs ?? {})).toBe(false);

    const needsYouPatch = applyAlertPreset("needs_you");
    expect(needsYouPatch).toEqual({
      notifications: true,
      alert_prefs: { finished: false, approval: true, failed: true, out_of_usage: true },
    });
    expect("quiet_at_desktop" in (needsYouPatch.alert_prefs ?? {})).toBe(false);

    expect(applyAlertPreset("off")).toEqual({ notifications: false });
  });
});

describe("createDesktopActiveThrottle", () => {
  it("fires immediately, throttles within the interval, and ignores when hidden", () => {
    let now = 10_000;
    let hidden = false;
    const send = vi.fn();
    const bump = createDesktopActiveThrottle({
      intervalMs: 30_000,
      now: () => now,
      isHidden: () => hidden,
      send,
    });

    bump();
    expect(send).toHaveBeenCalledTimes(1);

    // Within 30s: suppressed.
    now += 29_999;
    bump();
    expect(send).toHaveBeenCalledTimes(1);

    // At 30s: fires again.
    now += 1;
    bump();
    expect(send).toHaveBeenCalledTimes(2);

    // Hidden document: ignored even after interval elapses.
    now += 60_000;
    hidden = true;
    bump();
    expect(send).toHaveBeenCalledTimes(2);

    // Visible again: fires immediately since interval elapsed.
    hidden = false;
    bump();
    expect(send).toHaveBeenCalledTimes(3);
  });
});

describe("threadMenu mute entry", () => {
  it("shows Mute alerts / Unmute alerts when alertControls is supported", () => {
    const unmuted = threadMenu(BASE_FACTS);
    expect(unmuted.find((entry) => entry.id === "mute")?.label).toBe("Mute alerts");

    const muted = threadMenu({ ...BASE_FACTS, muted: true });
    expect(muted.find((entry) => entry.id === "mute")?.label).toBe("Unmute alerts");
  });

  it("hides Mute alerts when unsupported, archived, read-only, or sub-agent", () => {
    expect(threadMenu({ ...BASE_FACTS, alertControls: false }).some((e) => e.id === "mute")).toBe(false);
    expect(threadMenu({ ...BASE_FACTS, archived: true }).some((e) => e.id === "mute")).toBe(false);
    expect(threadMenu({ ...BASE_FACTS, change: false }).some((e) => e.id === "mute")).toBe(false);
    expect(threadMenu({ ...BASE_FACTS, topLevel: false }).some((e) => e.id === "mute")).toBe(false);
  });
});
