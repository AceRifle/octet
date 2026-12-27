// Fleet-wide AI program (vendor CLI) versions and updates across this computer
// and reachable Connect computers (Settings → Updates). Kept pure here so the
// aggregation, filtering, busy-thread skipping and confirmation copy can be
// unit-tested without React or a store.

import type { MachineState } from "./machines";
import { PROVIDER_INSTALL } from "./providerinstall";
import { PROVIDER_UPDATES, updatable, type UpdateRun } from "./providerupdates";
import { machineAnswering } from "./selfupdate";
import type { ConnectInfo, MachineInfo, ProviderInfo, ProviderVersion } from "./types";

/** Programs snapshot stored for another Connect computer (`state.programsThere[id]`). */
export interface RemoteProgramsSnapshot {
  versions: Readonly<Record<string, ProviderVersion>>;
  runs: Readonly<Record<string, UpdateRun>>;
}

export interface FleetProvidersInput {
  /** Display name for this computer (e.g. "This PC" or its Connect name). */
  hereName: string;
  /** Whether the app runs at a computer (false on a phone). */
  atComputer: boolean;
  /** Whether this computer's engine supports `provider_updates`. */
  canLookForVersions: boolean;
  /** Local computer's provider versions (`state.providerVersions`). */
  localVersions: Readonly<Record<string, ProviderVersion>>;
  /** Local computer's update/install runs (`state.providerUpdates`). */
  localRuns: Readonly<Record<string, UpdateRun>>;
  /** Connect's known computers (`state.connect?.machines ?? []`). */
  connectMachines?: readonly MachineInfo[];
  /** Live remote machine states (`state.machines`). */
  machines: Readonly<Record<string, MachineState>>;
  /** Remote computers' cached provider versions and runs (`state.programsThere`). */
  programsThere: Readonly<Record<string, RemoteProgramsSnapshot>>;
  /** This device's Connect rights (`state.connect?.rights ?? null`). */
  rights: ConnectInfo["rights"];
  /** Known provider display names and display ordering (`state.info?.providers ?? []`). */
  providers: readonly Pick<ProviderInfo, "id" | "name">[];
}

export interface FleetProviderItem {
  provider: string;
  label: string;
  installed: string;
  newest: string | null;
  updatable: boolean;
  busy: boolean;
  inUse: string | null;
  running: boolean;
  runEnd: { ok: boolean; text: string } | null;
  command: string | null;
  idleThreads: number;
  version: ProviderVersion;
  canAct: boolean;
}

export interface FleetProviderMachine {
  /** `null` for this computer, or the Connect machine id for a remote computer. */
  id: string | null;
  name: string;
  here: boolean;
  reachable: boolean;
  canAct: boolean;
  loaded: boolean;
  items: FleetProviderItem[];
}

export interface FleetUpdateTarget {
  machineId: string | null;
  machineName: string;
  provider: string;
  label: string;
  installed: string;
  newest: string;
  command: string;
  idleThreads: number;
}

export interface FleetProvidersSummary {
  machines: FleetProviderMachine[];
  updatableTargets: FleetUpdateTarget[];
  busyCount: number;
  anyRunning: boolean;
}

/** Plain-language title for the Settings → Updates AI programs section. */
export const FLEET_PROVIDERS_TITLE = "AI programs";

/** Plain-language description for the Settings → Updates AI programs section. */
export const FLEET_PROVIDERS_ABOUT =
  "Check and update installed AI programs (like Claude Code and Codex) across this computer and your reachable Connect computers. Programs in use by a working thread are skipped.";

/**
 * Summarize installed and updatable AI programs across this computer and all
 * reachable Connect computers that support `provider_updates`.
 */
export function fleetProvidersSummary(input: FleetProvidersInput): FleetProvidersSummary {
  const providerOrder = input.providers.map((provider) => provider.id);
  const labelOf = (id: string): string =>
    input.providers.find((provider) => provider.id === id)?.name ?? id;
  const rankOf = (id: string): number => {
    const idx = providerOrder.indexOf(id);
    return idx === -1 ? providerOrder.length : idx;
  };

  const buildItems = (
    versions: Readonly<Record<string, ProviderVersion>>,
    runs: Readonly<Record<string, UpdateRun>>,
    canAct: boolean,
  ): FleetProviderItem[] => {
    const installed = Object.values(versions)
      .filter((version) => (version.installed ?? "").trim() !== "")
      .sort((a, b) => rankOf(a.provider) - rankOf(b.provider) || a.provider.localeCompare(b.provider));

    return installed.map((version) => {
      const run = runs[version.provider];
      const isInstallRun = run?.kind === "install";
      const busy = version.busy === true;
      const inUseRaw = (version.in_use ?? "").trim();
      const inUse = inUseRaw === "" ? null : inUseRaw;
      const running = busy || (run !== undefined && run.end === null);
      const runEnd = run !== undefined && !isInstallRun ? run.end : null;
      const canUpdate = updatable(version);
      return {
        provider: version.provider,
        label: labelOf(version.provider),
        installed: (version.installed ?? "").trim(),
        newest: version.newest ?? null,
        updatable: canUpdate,
        busy,
        inUse,
        running,
        runEnd,
        command: version.update?.command ?? null,
        idleThreads: version.idle_threads ?? 0,
        version,
        canAct,
      };
    });
  };

  const fleetMachines: FleetProviderMachine[] = [];

  if (input.atComputer && input.canLookForVersions) {
    const localName = input.hereName.trim() || "This PC";
    fleetMachines.push({
      id: null,
      name: localName,
      here: true,
      reachable: true,
      canAct: true,
      loaded: Object.keys(input.localVersions).length > 0,
      items: buildItems(input.localVersions, input.localRuns, true),
    });
  }

  for (const machine of input.connectMachines ?? []) {
    if (machine.here) continue;
    const remoteState = input.machines[machine.id];
    const reachable = machineAnswering(machine, remoteState);
    if (!reachable) continue;
    const caps = remoteState?.capabilities ?? machine.capabilities;
    if (!caps.includes(PROVIDER_UPDATES)) continue;

    // Remote `provider_versions` is only queried when this device has `"everything"` rights
    // (`store.ts: loadProgramsThere`); skip unloaded remote rows for look-only devices so the UI
    // does not stay stuck on "Loading installed programs…".
    const there = input.programsThere[machine.id];
    if (input.rights !== "everything" && there === undefined) continue;

    // Remote `provider_update` requires `provider_install` on the remote engine
    // and `"everything"` rights on this device (`store.ts: updatesOn`).
    const canAct = input.rights === "everything" && caps.includes(PROVIDER_INSTALL);
    fleetMachines.push({
      id: machine.id,
      name: machine.name,
      here: false,
      reachable: true,
      canAct,
      loaded: there !== undefined,
      items: buildItems(there?.versions ?? {}, there?.runs ?? {}, canAct),
    });
  }

  const updatableTargets: FleetUpdateTarget[] = [];
  let busyCount = 0;
  let anyRunning = false;

  for (const machine of fleetMachines) {
    for (const item of machine.items) {
      if (item.running) anyRunning = true;
      if (!item.updatable) continue;
      if (item.inUse !== null) {
        if (machine.canAct) busyCount += 1;
        continue;
      }
      if (!item.running && machine.canAct && item.command !== null && item.newest !== null) {
        updatableTargets.push({
          machineId: machine.id,
          machineName: machine.name,
          provider: item.provider,
          label: item.label,
          installed: item.installed,
          newest: item.newest,
          command: item.command,
          idleThreads: item.idleThreads,
        });
      }
    }
  }

  return {
    machines: fleetMachines,
    updatableTargets,
    busyCount,
    anyRunning,
  };
}

/** Confirmation dialog title for updating one or more fleet AI programs. */
export function fleetConfirmTitle(targets: readonly FleetUpdateTarget[]): string {
  if (targets.length === 1) {
    const only = targets[0]!;
    return only.machineId === null ? `Update ${only.label}?` : `Update ${only.label} on ${only.machineName}?`;
  }
  return `Update ${targets.length} AI programs?`;
}

/** Plain-language summary note when one or more updatable programs are skipped because a thread is using them. */
export function fleetBusyNote(busyCount: number): string | null {
  if (busyCount <= 0) return null;
  if (busyCount === 1) return "1 updatable program is in use by a working thread and will be skipped.";
  return `${busyCount} updatable programs are in use by working threads and will be skipped.`;
}
