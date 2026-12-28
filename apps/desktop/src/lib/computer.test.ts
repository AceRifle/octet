// Unit tests for pure Computer Use logic (`computer.ts`, zero React/DOM).

import { describe, expect, it } from "vitest";

import {
  COMPUTER_CAP,
  COMPUTER_MODES,
  PERMANENT_EXCLUSIONS_SUMMARY,
  SANDBOX_BACKENDS,
  canUseComputerControl,
  computerAsk,
  computerBanner,
  formatExcludedApps,
  holderSummary,
  keyToComputerInput,
  parseExcludedApps,
  toComputerCoords,
} from "./computer";
import type { ComputerState, ComputerStatus, ComputerWindow } from "./types";

const sampleWindow: ComputerWindow = {
  id: "w1",
  app: "Notepad",
  exe: "notepad.exe",
  title: "notes.txt - Notepad",
  pid: 4200,
  bounds: { x: 100, y: 80, width: 800, height: 600 },
  focused: true,
  minimized: false,
  virtual_desktop: false,
  approved: true,
  sentinel: null,
};

const baseState = (more: Partial<ComputerState> = {}): ComputerState => ({
  enabled: true,
  mode: "scoped",
  holder: "idle",
  active_window: null,
  approved_apps: [],
  lock_owner: null,
  lock_owner_title: null,
  last_action: null,
  paused_reason: null,
  sandbox_active: false,
  sandbox_backend: null,
  sandbox_display: null,
  note: null,
  ...more,
});

const baseStatus = (more: Partial<ComputerStatus> = {}): ComputerStatus => ({
  enabled: true,
  remote_allowed: false,
  mode: "scoped",
  os: "windows",
  accessibility_ready: true,
  screen_capture_ready: true,
  input_ready: true,
  virtual_desktop_ready: true,
  sandbox_backends: ["virtual_desktop", "windows_sandbox", "docker_desktop"],
  missing_tools: [],
  permissions_hint: null,
  active_thread: null,
  active_app: null,
  sandbox_active: false,
  sandbox_backend: null,
  sandbox_display: null,
  sandbox_note: "",
  ...more,
});

describe("Computer Use constants and catalog descriptions", () => {
  it("exposes the capability name, modes, sandbox backends, and permanent exclusion summary", () => {
    expect(COMPUTER_CAP).toBe("computer_use");
    expect(COMPUTER_MODES.map((m) => m.id)).toEqual(["scoped", "virtual_desktop", "sandbox"]);
    for (const mode of COMPUTER_MODES) {
      expect(mode.label.length).toBeGreaterThan(0);
      expect(mode.description.length).toBeGreaterThan(0);
    }
    expect(SANDBOX_BACKENDS.map((b) => b.id)).toEqual(["virtual_desktop", "windows_sandbox", "docker_desktop"]);
    for (const backend of SANDBOX_BACKENDS) {
      expect(backend.label.length).toBeGreaterThan(0);
      expect(backend.description.length).toBeGreaterThan(0);
    }
    expect(PERMANENT_EXCLUSIONS_SUMMARY).toMatch(/Octet/i);
    expect(PERMANENT_EXCLUSIONS_SUMMARY).toMatch(/password managers/i);
    expect(PERMANENT_EXCLUSIONS_SUMMARY).toMatch(/UAC|security/i);
  });
});

describe("holderSummary", () => {
  it("describes unloaded and disabled states", () => {
    expect(holderSummary(null)).toMatchObject({ tone: "idle", label: "Not loaded" });
    expect(holderSummary(baseState({ enabled: false }))).toEqual({
      tone: "idle",
      label: "Off",
      detail: "Computer Use is turned off on this computer. Turn it on in Settings → Computer Use.",
    });
  });

  it("describes AI, user, paused, busy-elsewhere, and idle holders cleanly", () => {
    expect(holderSummary(baseState({ holder: "ai", active_window: sampleWindow, last_action: "Clicked Save" }))).toEqual({
      tone: "ai",
      label: "AI controlling Notepad",
      detail: "Clicked Save",
    });
    expect(holderSummary(baseState({ holder: "ai" }))).toMatchObject({
      tone: "ai",
      label: "AI in control",
    });
    expect(holderSummary(baseState({ holder: "user", active_window: sampleWindow }))).toMatchObject({
      tone: "user",
      label: "You have control",
      detail: expect.stringContaining("Notepad"),
    });
    expect(holderSummary(baseState({ holder: "paused", paused_reason: "Paused because Escape was pressed." }))).toEqual({
      tone: "paused",
      label: "Paused",
      detail: "Paused because Escape was pressed.",
    });
    expect(holderSummary(baseState({ holder: "idle", lock_owner: "t9", lock_owner_title: "Checkout check" }))).toEqual({
      tone: "idle",
      label: "Busy in another thread",
      detail: "“Checkout check” currently holds Computer Use control on this computer.",
    });
    expect(holderSummary(baseState({ holder: "idle", approved_apps: ["Notepad", "Calculator"] }))).toEqual({
      tone: "idle",
      label: "Idle",
      detail: "Ready. Approved for this thread: Notepad, Calculator.",
    });
    expect(holderSummary(baseState({ holder: "idle" }))).toEqual({
      tone: "idle",
      label: "Idle",
      detail: "No desktop app is being controlled right now.",
    });
  });
});

describe("canUseComputerControl", () => {
  it("blocks look-only devices and disabled or non-remote machines while keeping safety note clear", () => {
    const lookOnly = canUseComputerControl({ canAct: false, isRemoteMachine: true, status: baseStatus({ remote_allowed: true }) });
    expect(lookOnly.allowed).toBe(false);
    expect(lookOnly.reason).toMatch(/only look/i);

    const disabled = canUseComputerControl({ canAct: true, isRemoteMachine: false, status: baseStatus({ enabled: false }) });
    expect(disabled.allowed).toBe(false);
    expect(disabled.reason).toMatch(/turned off/i);

    const localAllowed = canUseComputerControl({ canAct: true, isRemoteMachine: false, status: baseStatus({ enabled: true, remote_allowed: false }) });
    expect(localAllowed).toEqual({ allowed: true, reason: null });

    const remoteOff = canUseComputerControl({ canAct: true, isRemoteMachine: true, status: baseStatus({ enabled: true, remote_allowed: false }) });
    expect(remoteOff.allowed).toBe(false);
    expect(remoteOff.reason).toMatch(/Remote/i);
    expect(remoteOff.reason).toMatch(/Emergency stop and pause remain available/i);

    const remoteOn = canUseComputerControl({ canAct: true, isRemoteMachine: true, status: baseStatus({ enabled: true, remote_allowed: true }) });
    expect(remoteOn).toEqual({ allowed: true, reason: null });

    const unloaded = canUseComputerControl({ canAct: true, isRemoteMachine: false, status: null });
    expect(unloaded).toEqual({ allowed: true, reason: null });
  });
});

describe("toComputerCoords", () => {
  const box = { left: 100, top: 50, width: 400, height: 200 };

  it("maps pointer points into integer frame pixels strictly inside 0..width-1 and 0..height-1", () => {
    expect(toComputerCoords(100, 50, box, 800, 600)).toEqual({ x: 0, y: 0 });
    expect(toComputerCoords(300, 150, box, 800, 600)).toEqual({ x: 400, y: 300 });
    expect(toComputerCoords(500, 250, box, 800, 600)).toEqual({ x: 799, y: 599 });
    // Out-of-bounds pointer positions clamp safely inside the frame.
    expect(toComputerCoords(-20, -10, box, 800, 600)).toEqual({ x: 0, y: 0 });
    expect(toComputerCoords(999, 999, box, 800, 600)).toEqual({ x: 799, y: 599 });
    // 1x1 edge case stays strictly inside [0, 0].
    expect(toComputerCoords(250, 100, box, 1, 1)).toEqual({ x: 0, y: 0 });
  });

  it("returns null for empty or non-finite boxes and frame sizes", () => {
    expect(toComputerCoords(100, 50, { left: 0, top: 0, width: 0, height: 200 }, 800, 600)).toBeNull();
    expect(toComputerCoords(100, 50, { left: 0, top: 0, width: 400, height: -5 }, 800, 600)).toBeNull();
    expect(toComputerCoords(100, 50, box, 0, 600)).toBeNull();
    expect(toComputerCoords(100, 50, box, 800, -1)).toBeNull();
    expect(toComputerCoords(Number.NaN, 50, box, 800, 600)).toBeNull();
    expect(toComputerCoords(100, Number.POSITIVE_INFINITY, box, 800, 600)).toBeNull();
  });
});

describe("parseExcludedApps and formatExcludedApps", () => {
  it("splits on commas and newlines, trims, drops empties, and deduplicates case-insensitively", () => {
    const parsed = parseExcludedApps("  Slack, Discord \n slack \r\n ,Signal,\n  DISCORD  \n");
    expect(parsed).toEqual(["Slack", "Discord", "Signal"]);
    expect(formatExcludedApps(parsed)).toBe("Slack\nDiscord\nSignal");
    expect(formatExcludedApps(["  Alpha ", "alpha", "", "Beta"])).toBe("Alpha\nBeta");
    expect(parseExcludedApps("   , \n  ")).toEqual([]);
  });
});

describe("computerBanner", () => {
  it("hides when alert is null or inactive and shows clear copy when active", () => {
    expect(computerBanner(null)).toEqual({ visible: false, title: "", detail: "", thread: null });
    expect(computerBanner({ active: false, thread: "t1", app: "Notepad", message: "Done" })).toEqual({
      visible: false,
      title: "",
      detail: "",
      thread: null,
    });
    expect(
      computerBanner({ active: true, thread: "t3", app: "Notepad", message: "Clicking Save in Notepad" }),
    ).toEqual({
      visible: true,
      title: "Computer Use active in Notepad",
      detail: "Clicking Save in Notepad",
      thread: "t3",
    });
    const fallback = computerBanner({ active: true, thread: null, app: null, message: null });
    expect(fallback.visible).toBe(true);
    expect(fallback.title).toBe("Computer Use active");
    expect(fallback.detail).toMatch(/Escape|Emergency stop/i);
    expect(fallback.thread).toBeNull();
  });
});

describe("keyToComputerInput", () => {
  it("ignores lone modifiers and dead/unidentified keys", () => {
    for (const key of ["", "Control", "Shift", "Alt", "Meta", "AltGraph", "OS", "Dead", "Process", "Unidentified"]) {
      expect(keyToComputerInput(key, { ctrl: key === "Control", shift: key === "Shift" })).toBeNull();
    }
  });

  it("maps plain printable characters (including shifted letters and space) to type input", () => {
    expect(keyToComputerInput("a", {})).toEqual({ kind: "type", text: "a" });
    expect(keyToComputerInput("A", { shift: true })).toEqual({ kind: "type", text: "A" });
    expect(keyToComputerInput("!", { shift: true })).toEqual({ kind: "type", text: "!" });
    expect(keyToComputerInput(" ", {})).toEqual({ kind: "type", text: " " });
  });

  it("maps shortcuts and named keys to key input with normalized modifiers", () => {
    expect(keyToComputerInput("s", { ctrl: true })).toEqual({ kind: "key", key: "s", modifiers: ["ctrl"] });
    expect(keyToComputerInput("P", { ctrl: true, shift: true })).toEqual({
      kind: "key",
      key: "p",
      modifiers: ["ctrl", "shift"],
    });
    expect(keyToComputerInput(" ", { ctrl: true })).toEqual({ kind: "key", key: "Space", modifiers: ["ctrl"] });
    expect(keyToComputerInput("Enter", {})).toEqual({ kind: "key", key: "Enter" });
    expect(keyToComputerInput("Enter", { ctrl: true, alt: true })).toEqual({
      kind: "key",
      key: "Enter",
      modifiers: ["ctrl", "alt"],
    });
    expect(keyToComputerInput("Escape", {})).toEqual({ kind: "key", key: "Escape" });
    expect(keyToComputerInput("ArrowDown", { shift: true })).toEqual({
      kind: "key",
      key: "ArrowDown",
      modifiers: ["shift"],
    });
    expect(keyToComputerInput("c", { meta: true })).toEqual({ kind: "key", key: "c", modifiers: ["meta"] });
  });
});

describe("computerAsk", () => {
  it("returns null for non-Computer-Use tools", () => {
    expect(computerAsk("shell", "ls", {})).toBeNull();
    expect(computerAsk("browser_open", "Open site", {})).toBeNull();
  });

  it("formats regular read, act, and launch approval cards with per-app and thread-wide buttons", () => {
    const act = computerAsk("computer_act", "Clicked in Firefox", {
      app: "Firefox",
      kind: "act",
      action: "Clicked in Firefox",
      window_title: "Google News — Mozilla Firefox",
    });
    expect(act).toEqual({
      head: "Control Firefox",
      app: "Firefox",
      windowTitle: "Google News — Mozilla Firefox",
      launchCommand: "",
      action: "Clicked in Firefox",
      sentinelWarning: null,
      allow: "Allow Firefox",
      allowAll: "Allow all apps in this thread",
    });

    const launch = computerAsk("mcp__octet__computer_launch", "Launch spotify", {
      app: "spotify",
      kind: "launch",
      launch_app: "spotify",
      args: ["--minimized"],
    });
    expect(launch?.head).toBe("Launch spotify");
    expect(launch?.launchCommand).toBe("spotify --minimized");
    expect(launch?.allow).toBe("Allow spotify");
    expect(launch?.allowAll).toBe("Allow all apps in this thread");
  });

  it("omits thread-wide approval and shows Sentinel warning for high-privilege apps", () => {
    const sentinel = computerAsk("computer_act", "High-privilege app", {
      app: "regedit",
      kind: "act",
      action: "Focused regedit",
      high_privilege: true,
      sentinel_warning: "This is a system settings or administration tool.",
    });
    expect(sentinel).toMatchObject({
      head: "High-privilege app: control regedit",
      app: "regedit",
      sentinelWarning: "This is a system settings or administration tool.",
      allow: "Allow regedit",
      allowAll: null,
    });
  });

  it("formats UAC, elevated window, dangerous shortcut, and risky control danger prompts clearly", () => {
    const uac = computerAsk("computer_act", "System security or admin prompt on screen.", {
      kind: "uac_prompt",
      high_privilege: true,
      window_title: "User Account Control",
    });
    expect(uac).toMatchObject({
      head: "System security or admin prompt",
      allow: "Continue",
      allowAll: null,
    });

    const elevated = computerAsk("computer_act", "Administrator window", {
      kind: "elevated_window",
      app: "Installer",
      high_privilege: true,
    });
    expect(elevated).toMatchObject({
      head: "Administrator window: Installer",
      allow: "Continue",
      allowAll: null,
    });

    const shortcut = computerAsk("computer_act", "Confirm shortcut (Shift+Delete)", {
      kind: "dangerous_shortcut",
      high_privilege: true,
      reason: "Shift+Delete permanently deletes items.",
    });
    expect(shortcut).toMatchObject({
      head: "Confirm keyboard shortcut",
      allow: "Allow shortcut",
      allowAll: null,
    });

    const risky = computerAsk("computer_act", "Confirm sensitive action: Deletes selected item(s)", {
      kind: "risky_control",
      high_privilege: true,
      app: "Mail",
      reason: "Sends a message or email (\"Send\").",
    });
    expect(risky).toMatchObject({
      head: "Confirm sensitive action",
      allow: "Allow action",
      allowAll: null,
    });
  });
});
