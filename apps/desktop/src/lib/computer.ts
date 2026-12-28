// Pure logic for Octet Computer Use (zero React, zero DOM): mode and sandbox
// descriptions, holder status summaries, control permissions (including
// look-only devices and remote-control opt-in), frame coordinate mapping,
// excluded app list parsing, alert banner copy, and keyboard event translation.

import type { ComputerAlert, ComputerInput, ComputerMode, ComputerState, ComputerStatus } from "./types";

/** Engine capability name for desktop Computer Use (`proto.rs`: `CAPABILITIES`). */
export const COMPUTER_CAP = "computer_use";

/** Plain-language descriptions for each desktop isolation mode (`Settings.computer_use_mode`). */
export const COMPUTER_MODES: readonly { id: ComputerMode; label: string; description: string }[] = [
  {
    id: "scoped",
    label: "Approved apps on this desktop",
    description: "The AI only sees and controls desktop apps you approve for that thread.",
  },
  {
    id: "virtual_desktop",
    label: "Isolated virtual desktop",
    description: "Runs approved apps on a separate desktop so they stay out of your way.",
  },
  {
    id: "sandbox",
    label: "Sandboxed desktop",
    description: "Runs desktop apps inside an isolated sandbox backend such as Windows Sandbox or Docker Desktop.",
  },
] as const;

export type SandboxBackendId = "virtual_desktop" | "windows_sandbox" | "docker_desktop";

/** Plain-language labels and descriptions for each supported sandboxed desktop backend. */
export const SANDBOX_BACKENDS: readonly { id: SandboxBackendId; label: string; description: string }[] = [
  {
    id: "virtual_desktop",
    label: "Virtual desktop",
    description: "A separate desktop session on this computer with minimal overhead.",
  },
  {
    id: "windows_sandbox",
    label: "Windows Sandbox",
    description: "A disposable Windows desktop that resets completely when stopped.",
  },
  {
    id: "docker_desktop",
    label: "Docker Desktop",
    description: "A containerized Linux desktop with optional read-only or writable project mounting.",
  },
] as const;

/** Concise plain-language summary of protections and danger prompts. */
export const PERMANENT_EXCLUSIONS_SUMMARY =
  "The AI sees and uses your real screen directly. Password managers (1Password, Bitwarden, KeePassXC, Dashlane, LastPass, Keychain Access) and extra excluded apps are automatically blacked out of screenshots and blocked from input, Octet itself is protected, and Octet asks before admin/UAC prompts, system-admin tools, or irreversible actions (Delete, Pay, Send).";

export interface HolderSummary {
  tone: "idle" | "ai" | "user" | "paused";
  label: string;
  detail: string;
}

/** Plain-language badge and explanation for who currently controls Computer Use on a thread. */
export function holderSummary(state: ComputerState | null): HolderSummary {
  if (state === null) {
    return {
      tone: "idle",
      label: "Not loaded",
      detail: "Computer Use status has not been loaded for this thread yet.",
    };
  }
  if (!state.enabled) {
    return {
      tone: "idle",
      label: "Off",
      detail: "Computer Use is turned off on this computer. Turn it on in Settings → Computer Use.",
    };
  }
  const app = state.active_window?.app?.trim() || null;
  switch (state.holder) {
    case "ai":
      return {
        tone: "ai",
        label: app !== null ? `AI controlling ${app}` : "AI in control",
        detail:
          state.last_action?.trim() ||
          (app !== null
            ? `The AI is controlling ${app}. Press Escape or move the mouse to pause.`
            : "The AI currently holds desktop control. Press Escape or move the mouse to pause."),
      };
    case "user":
      return {
        tone: "user",
        label: "You have control",
        detail:
          app !== null
            ? `Your clicks and keys go directly to ${app}. Hand back when you are ready for the AI to continue.`
            : "You took over Computer Use. Hand back when you are ready for the AI to continue.",
      };
    case "paused":
      return {
        tone: "paused",
        label: "Paused",
        detail:
          state.paused_reason?.trim() ||
          "Computer Use is paused. Take over yourself or hand back to let the AI continue.",
      };
    case "idle": {
      if (state.lock_owner) {
        const owner = state.lock_owner_title?.trim() ? `“${state.lock_owner_title.trim()}”` : state.lock_owner;
        return {
          tone: "idle",
          label: "Busy in another thread",
          detail: `${owner} currently holds Computer Use control on this computer.`,
        };
      }
      if (state.approved_apps.length > 0) {
        return {
          tone: "idle",
          label: "Idle",
          detail: `Ready. Approved for this thread: ${state.approved_apps.join(", ")}.`,
        };
      }
      return {
        tone: "idle",
        label: "Idle",
        detail: "No desktop app is being controlled right now.",
      };
    }
  }
}

/**
 * Whether this device may take over, hand back, revoke apps, start/stop sandboxes,
 * or forward live input on the target computer. Emergency stop and pause always
 * remain available whenever `canAct` is true.
 */
export function canUseComputerControl(options: {
  canAct: boolean;
  isRemoteMachine: boolean;
  status: ComputerStatus | null;
}): { allowed: boolean; reason: string | null } {
  if (!options.canAct) {
    return {
      allowed: false,
      reason: "This device may only look at this computer. You can watch, but you cannot control apps or send input from here.",
    };
  }
  if (options.status !== null && !options.status.enabled) {
    return {
      allowed: false,
      reason: "Computer Use is turned off on this computer. Turn it on in Settings → Computer Use.",
    };
  }
  if (options.isRemoteMachine && options.status !== null && !options.status.remote_allowed) {
    return {
      allowed: false,
      reason:
        "Remote Computer Use control is turned off on this computer. Turn it on in Settings → Computer Use. Emergency stop and pause remain available.",
    };
  }
  return { allowed: true, reason: null };
}

/**
 * Map browser pointer coordinates (`clientX`, `clientY`) relative to the
 * rendered preview box into integer pixel coordinates strictly inside
 * `0..frameWidth-1`, `0..frameHeight-1`. Returns `null` if the box or frame
 * dimensions are invalid or empty.
 */
export function toComputerCoords(
  clientX: number,
  clientY: number,
  box: { left: number; top: number; width: number; height: number },
  frameWidth: number,
  frameHeight: number,
): { x: number; y: number } | null {
  if (
    !Number.isFinite(clientX) ||
    !Number.isFinite(clientY) ||
    !Number.isFinite(box.left) ||
    !Number.isFinite(box.top) ||
    !Number.isFinite(box.width) ||
    !Number.isFinite(box.height) ||
    !Number.isFinite(frameWidth) ||
    !Number.isFinite(frameHeight)
  ) {
    return null;
  }
  if (box.width <= 0 || box.height <= 0 || frameWidth <= 0 || frameHeight <= 0) return null;
  const maxX = Math.floor(frameWidth) - 1;
  const maxY = Math.floor(frameHeight) - 1;
  if (maxX < 0 || maxY < 0) return null;

  const rawX = ((clientX - box.left) / box.width) * frameWidth;
  const rawY = ((clientY - box.top) / box.height) * frameHeight;
  const x = Math.min(maxX, Math.max(0, Math.round(rawX))) || 0;
  const y = Math.min(maxY, Math.max(0, Math.round(rawY))) || 0;
  return { x, y };
}

/**
 * Parse a multiline or comma-separated list of excluded app names, trimming
 * whitespace, dropping empties, and deduplicating case-insensitively while
 * preserving first-seen casing and order.
 */
export function parseExcludedApps(raw: string): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const part of raw.split(/[\r\n,]+/)) {
    const trimmed = part.trim();
    if (trimmed === "") continue;
    const key = trimmed.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(trimmed);
  }
  return out;
}

/** Format excluded app names one per line for editing in Settings. */
export function formatExcludedApps(apps: readonly string[]): string {
  return parseExcludedApps(apps.join("\n")).join("\n");
}

/** High-visibility banner text for an active `ComputerAlert` notification. */
export function computerBanner(alert: ComputerAlert | null): {
  visible: boolean;
  title: string;
  detail: string;
  thread: string | null;
} {
  if (alert === null || !alert.active) {
    return { visible: false, title: "", detail: "", thread: null };
  }
  const app = alert.app?.trim() || null;
  const title = app !== null ? `Computer Use active in ${app}` : "Computer Use active";
  const detail =
    alert.message?.trim() ||
    (app !== null
      ? `An AI thread is controlling ${app}. Press Escape or click Emergency stop to stop immediately.`
      : "An AI thread is controlling a desktop app. Press Escape or click Emergency stop to stop immediately.");
  return {
    visible: true,
    title,
    detail,
    thread: alert.thread ?? null,
  };
}

const IGNORED_KEYS = new Set([
  "",
  "Control",
  "Shift",
  "Alt",
  "Meta",
  "AltGraph",
  "OS",
  "Dead",
  "Process",
  "Unidentified",
]);

/**
 * Translate a browser KeyboardEvent's `key` and modifier flags into a
 * `ComputerInput` payload (`type` for plain single printable characters, `key`
 * for named keys and shortcuts). Returns `null` for lone modifier presses and
 * IME/unidentified keys.
 */
export function keyToComputerInput(
  key: string,
  modifiers: { ctrl?: boolean; alt?: boolean; shift?: boolean; meta?: boolean } = {},
): ComputerInput | null {
  if (IGNORED_KEYS.has(key)) return null;
  const hasShortcutModifier = Boolean(modifiers.ctrl || modifiers.alt || modifiers.meta);
  if (key.length === 1 && !hasShortcutModifier) {
    return { kind: "type", text: key };
  }
  const mods: string[] = [];
  if (modifiers.ctrl) mods.push("ctrl");
  if (modifiers.alt) mods.push("alt");
  if (modifiers.shift) mods.push("shift");
  if (modifiers.meta) mods.push("meta");
  const normalizedKey = key === " " ? "Space" : key.length === 1 ? key.toLowerCase() : key;
  return mods.length > 0 ? { kind: "key", key: normalizedKey, modifiers: mods } : { kind: "key", key: normalizedKey };
}

export interface ComputerAsk {
  /** Short heading ("Control Firefox", "Read Notepad", "Launch Spotify"). */
  head: string;
  /** Target desktop app name when known. */
  app: string;
  /** Target window title when known (distinct from app). */
  windowTitle: string;
  /** Full launch command line when launching an app. */
  launchCommand: string;
  /** Plain-language summary of the specific action requested. */
  action: string;
  /** High-privilege Sentinel warning text when applicable. */
  sentinelWarning: string | null;
  /** Label for the primary single-app approval button. */
  allow: string;
  /** Label for the thread-wide approval button, or `null` for high-privilege apps (always per-app). */
  allowAll: string | null;
}

/**
 * Parse a Computer Use approval request (`computer_snapshot`, `computer_act`,
 * `computer_screenshot`, `computer_wait`, `computer_launch`) into structured
 * card copy. Returns `null` for non-Computer-Use approval cards.
 */
export function computerAsk(tool: string, summary: string, detail: unknown): ComputerAsk | null {
  const bare = tool
    .trim()
    .replace(/^mcp__octet__/, "")
    .replace(/^octet[./_]/, "")
    .toLowerCase();
  if (!bare.startsWith("computer_")) return null;

  const d = detail !== null && typeof detail === "object" && !Array.isArray(detail) ? (detail as Record<string, unknown>) : {};
  const str = (key: string) => (typeof d[key] === "string" ? d[key].trim() : "");
  const kind = str("kind");
  const app = str("app");
  const windowTitle = str("window_title");
  const action = str("action") || summary.trim();
  const highPrivilege = d.high_privilege === true;
  const reason = str("reason");
  const sentinelWarning =
    str("sentinel_warning") || reason || (highPrivilege ? "This is a sensitive or high-privilege action." : null);

  let launchCommand = "";
  if (kind === "launch" || bare === "computer_launch") {
    const launchApp = str("launch_app") || app;
    const args = Array.isArray(d.args) ? d.args.filter((a): a is string => typeof a === "string") : [];
    const parts = [launchApp, ...args].filter((p) => p !== "");
    launchCommand = parts.join(" ");
  }

  if (kind === "uac_prompt") {
    return {
      head: "System security or admin prompt",
      app,
      windowTitle,
      launchCommand: "",
      action: summary.trim() || action,
      sentinelWarning: "Accept or dismiss the OS security/admin prompt directly on screen, then click Continue.",
      allow: "Continue",
      allowAll: null,
    };
  }
  if (kind === "elevated_window") {
    return {
      head: app !== "" ? `Administrator window: ${app}` : "Administrator window",
      app,
      windowTitle: windowTitle !== app ? windowTitle : "",
      launchCommand: "",
      action,
      sentinelWarning: "Windows restricts automated input into elevated apps. Handle on screen or click Continue.",
      allow: "Continue",
      allowAll: null,
    };
  }
  if (kind === "dangerous_shortcut") {
    return {
      head: "Confirm keyboard shortcut",
      app,
      windowTitle: "",
      launchCommand: "",
      action: summary.trim() || action,
      sentinelWarning: reason || "This keyboard shortcut can delete data or lock/interrupt your session.",
      allow: "Allow shortcut",
      allowAll: null,
    };
  }
  if (kind === "risky_control") {
    return {
      head: "Confirm sensitive action",
      app,
      windowTitle: windowTitle !== app ? windowTitle : "",
      launchCommand: "",
      action: summary.trim() || action,
      sentinelWarning: reason || "This control looks irreversible or security-sensitive.",
      allow: "Allow action",
      allowAll: null,
    };
  }

  const verb = kind === "read" ? "Read" : kind === "launch" ? "Launch" : "Control";
  const head = highPrivilege
    ? app !== ""
      ? `High-privilege app: ${verb.toLowerCase()} ${app}`
      : `High-privilege desktop action`
    : app !== ""
      ? `${verb} ${app}`
      : "Desktop Computer Use";

  const allow = app !== "" ? `Allow ${app}` : "Allow";
  const allowAll = highPrivilege
    ? null
    : kind === "read"
      ? "Allow reading any app in this thread"
      : "Allow all apps in this thread";

  return {
    head,
    app,
    windowTitle: windowTitle !== app ? windowTitle : "",
    launchCommand,
    action,
    sentinelWarning,
    allow,
    allowAll,
  };
}
