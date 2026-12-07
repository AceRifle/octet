// Updating Octet itself — automatically on each computer, and on demand for
// your other computers through Connect (capability `self_update`).
// Kept pure here so the rules and plain-language lines can be tested directly.

import { ago } from "./format";
import type { MachineState } from "./machines";
import type { ConnectInfo, MachineInfo, OctetUpdatePhase, OctetUpdateStatus, Settings } from "./types";

/** The engine capability name for self-update and automatic updates. */
export const SELF_UPDATE = "self_update";

export const AUTO_UPDATE_TITLE = "Update Octet automatically";
export const AUTO_UPDATE_ABOUT =
  "Checks for new signed versions and installs them in the background. On this computer it waits until you close Octet or click Restart; headless servers restart by themselves without interrupting running threads.";

export const OTHER_COMPUTERS_TITLE = "Other computers";
export const OTHER_COMPUTERS_ABOUT =
  "Check for and install Octet updates on your other computers through Connect. Running threads keep working.";
export const PHONE_UPDATES_NOTE =
  "Android phones get new versions through Connect once the computer running Connect updates.";

/** Whether automatic updates are switched on (the default: on). */
export function autoUpdateOn(settings: Settings | null): boolean {
  return settings?.auto_update !== false;
}

/** Compare two dot-separated version strings (`candidate > current`). */
export function isNewerVersion(candidate: string | null | undefined, current: string | null | undefined): boolean {
  const a = parseVersion(candidate);
  const b = parseVersion(current);
  if (a === null || b === null) return false;
  for (let i = 0; i < 3; i += 1) {
    if (a.nums[i]! !== b.nums[i]!) return a.nums[i]! > b.nums[i]!;
  }
  // A stable release (`1.9.0`) is newer than a pre-release (`1.9.0-rc1`).
  if (a.pre === null && b.pre !== null) return true;
  if (a.pre !== null && b.pre === null) return false;
  return a.pre !== null && b.pre !== null && a.pre > b.pre;
}

function parseVersion(raw: string | null | undefined): { nums: [number, number, number]; pre: string | null } | null {
  if (raw === null || raw === undefined) return null;
  const trimmed = raw.trim().replace(/^v/, "");
  if (trimmed === "") return null;
  const dash = trimmed.indexOf("-");
  const core = dash === -1 ? trimmed : trimmed.slice(0, dash);
  const pre = dash === -1 ? null : trimmed.slice(dash + 1);
  const parts = core.split(".");
  if (parts.length < 2 || parts.length > 3) return null;
  const nums = [Number(parts[0]), Number(parts[1]), Number(parts[2] ?? "0")];
  if (nums.some((n) => !Number.isInteger(n) || n < 0)) return null;
  return { nums: [nums[0]!, nums[1]!, nums[2]!], pre };
}

/** Whether a computer in Connect is answering its own engine right now (not offline, not closed/mirror). */
export function machineAnswering(machine: MachineInfo, state: MachineState | undefined): boolean {
  if (state !== undefined) {
    return state.online && state.reach === "up" && state.reading !== "copy";
  }
  return machine.online && machine.reach === "up" && machine.reading !== "copy";
}

/** Whether a computer's engine advertises `self_update`. */
export function machineHasSelfUpdate(machine: MachineInfo, state: MachineState | undefined): boolean {
  const caps = state?.capabilities ?? machine.capabilities;
  return caps.includes(SELF_UPDATE);
}

/** What action button a Connect computer's Octet-update row offers. */
export type MachineUpdateAction = "update" | "restart" | "check" | "busy" | "none";

export interface MachineUpdateView {
  id: string;
  name: string;
  version: string;
  available: string | null;
  installed: string | null;
  phase: OctetUpdatePhase;
  /** Whether this window can ask that computer to check right now. */
  canCheck: boolean;
  /** Whether this window can tell that computer to install/restart right now. */
  canAct: boolean;
  /** Whether the engine is reachable, answers itself, and is too old for `self_update`. */
  tooOld: boolean;
  action: MachineUpdateAction;
  buttonLabel: string | null;
  /** One plain sentence describing this computer's update state. */
  summary: string;
  /** Non-null when an explicit check or update failed. */
  error: string | null;
}

/**
 * Derive the plain-language status and button for one Connect computer,
 * usable both in Settings → Updates and inline in Settings → Connect.
 */
export function machineUpdateView(
  machine: MachineInfo,
  state: MachineState | undefined,
  status: OctetUpdateStatus | undefined,
  rights: ConnectInfo["rights"],
  newestKnown: string | null = null,
): MachineUpdateView {
  const version = status?.current || state?.version || machine.version || "";
  const answering = machineAnswering(machine, state);
  const supports = machineHasSelfUpdate(machine, state);
  const canCheck = answering && supports;
  const canAct = canCheck && rights !== "look";
  const tooOld = answering && !supports;

  const phase: OctetUpdatePhase = status?.phase ?? "idle";
  const installed = status?.installed ?? null;
  let available = status?.available ?? null;
  // If we already know a newer release exists (e.g. from this PC or another
  // machine) and this machine hasn't explicitly reported up-to-date on it,
  // still surface it so the user sees which computers are behind.
  if (available === null && installed === null && version !== "" && isNewerVersion(newestKnown, version)) {
    available = newestKnown;
  }
  const error = status?.error ?? null;

  if (!answering) {
    const summary = machine.closed
      ? "Closed to other devices — update it on that computer."
      : machine.online
        ? "Reconnecting…"
        : supports
          ? "Offline — updates automatically when it comes back online."
          : "Offline.";
    return {
      id: machine.id,
      name: machine.name,
      version,
      available,
      installed,
      phase: "idle",
      canCheck: false,
      canAct: false,
      tooOld: false,
      action: "none",
      buttonLabel: null,
      summary,
      error: null,
    };
  }

  if (tooOld) {
    const verPart = version !== "" ? `Octet ${version} — ` : "";
    return {
      id: machine.id,
      name: machine.name,
      version,
      available,
      installed: null,
      phase: "idle",
      canCheck: false,
      canAct: false,
      tooOld: true,
      action: "none",
      buttonLabel: null,
      summary: `${verPart}too old to update from here. Run octet update on ${machine.name} once; after that it can update here and on its own.`,
      error: null,
    };
  }

  if (phase === "restarting") {
    const target = installed ?? available;
    return {
      id: machine.id,
      name: machine.name,
      version,
      available,
      installed,
      phase,
      canCheck,
      canAct,
      tooOld: false,
      action: "busy",
      buttonLabel: "Restarting…",
      summary: target ? `Restarting into ${target}… Running threads keep working.` : "Restarting into the new version…",
      error: null,
    };
  }

  if (phase === "updating") {
    return {
      id: machine.id,
      name: machine.name,
      version,
      available,
      installed,
      phase,
      canCheck,
      canAct,
      tooOld: false,
      action: "busy",
      buttonLabel: "Updating…",
      summary: "Downloading and installing the update… Running threads keep working.",
      error: null,
    };
  }

  if (phase === "checking") {
    return {
      id: machine.id,
      name: machine.name,
      version,
      available,
      installed,
      phase,
      canCheck,
      canAct,
      tooOld: false,
      action: "busy",
      buttonLabel: "Checking…",
      summary: "Checking for updates…",
      error: null,
    };
  }

  if (installed !== null) {
    return {
      id: machine.id,
      name: machine.name,
      version,
      available: installed,
      installed,
      phase,
      canCheck,
      canAct,
      tooOld: false,
      action: canAct ? "restart" : "none",
      buttonLabel: canAct ? `Restart into ${installed}` : null,
      summary: canAct
        ? `Version ${installed} is installed and ready to restart. Running threads keep working.`
        : `Version ${installed} is installed and waiting to restart. This device may only look.`,
      error,
    };
  }

  if (available !== null) {
    return {
      id: machine.id,
      name: machine.name,
      version,
      available,
      installed: null,
      phase,
      canCheck,
      canAct,
      tooOld: false,
      action: canAct ? "update" : "none",
      buttonLabel: canAct ? `Update to ${available}` : null,
      summary:
        error !== null
          ? error
          : canAct
            ? `Version ${available} is available. Running threads keep working.`
            : `Version ${available} is available. This device may only look.`,
      error,
    };
  }

  const checkedText = status?.checked_at ? `Up to date (checked ${ago(status.checked_at)}).` : "Up to date.";
  return {
    id: machine.id,
    name: machine.name,
    version,
    available: null,
    installed: null,
    phase,
    canCheck,
    canAct,
    tooOld: false,
    action: "check",
    buttonLabel: "Check",
    summary: error ?? (status !== undefined ? checkedText : "Ready to check for updates."),
    error,
  };
}

/** The highest version seen across this computer and all Connect computers (to spot older ones behind). */
export function newestKnownVersion(
  localVersion: string | null | undefined,
  localAvailable: string | null | undefined,
  statuses: Readonly<Record<string, OctetUpdateStatus>>,
  machines: readonly MachineInfo[],
): string | null {
  let best: string | null = null;
  const consider = (ver: string | null | undefined) => {
    if (ver && (best === null || isNewerVersion(ver, best))) best = ver;
  };
  consider(localVersion);
  consider(localAvailable);
  for (const status of Object.values(statuses)) {
    consider(status.current);
    consider(status.available);
    consider(status.installed);
  }
  for (const machine of machines) {
    consider(machine.version);
  }
  return best;
}

/** Plain-language summary for this computer's row in Settings → Updates. */
export function localUpdateSummary(
  status: OctetUpdateStatus | undefined,
  fallback: { available: string | null; phase: string; problem: string | null; checkedNow: boolean },
  defaultAbout: string,
): {
  available: string | null;
  installed: string | null;
  busy: boolean;
  phase: "idle" | "checking" | "installing" | "restarting";
  summary: string;
  buttonLabel: string;
} {
  const installed = status?.installed ?? null;
  const available = installed ?? status?.available ?? fallback.available;
  const phase: "idle" | "checking" | "installing" | "restarting" =
    status?.phase === "restarting"
      ? "restarting"
      : status?.phase === "updating" || fallback.phase === "installing"
        ? "installing"
        : status?.phase === "checking" || fallback.phase === "checking"
          ? "checking"
          : "idle";
  const problem = status?.error ?? fallback.problem;

  if (phase === "restarting") {
    return {
      available,
      installed,
      busy: true,
      phase,
      summary: "Restarting into the new version. The window reopens by itself; your threads keep working.",
      buttonLabel: "Restarting…",
    };
  }
  if (phase === "installing") {
    return {
      available,
      installed,
      busy: true,
      phase,
      summary: "Installing the update. The window reopens by itself; your threads keep working.",
      buttonLabel: "Installing…",
    };
  }
  if (phase === "checking") {
    return {
      available,
      installed,
      busy: true,
      phase,
      summary: "Checking for updates…",
      buttonLabel: "Checking…",
    };
  }
  if (installed !== null) {
    return {
      available: installed,
      installed,
      busy: false,
      phase,
      summary: `Version ${installed} is already installed. Restart to switch over — your threads keep working.`,
      buttonLabel: `Restart into ${installed}`,
    };
  }
  if (available !== null) {
    return {
      available,
      installed: null,
      busy: false,
      phase,
      summary: problem ?? `Version ${available} is available. Installing it does not interrupt running threads.`,
      buttonLabel: `Install ${available}`,
    };
  }
  return {
    available: null,
    installed: null,
    busy: false,
    phase,
    summary: problem ?? (fallback.checkedNow || status?.checked_at ? "You have the newest version." : defaultAbout),
    buttonLabel: "Check now",
  };
}
