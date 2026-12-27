// Fleet-wide AI program versions and updates (Settings → Updates):
// aggregation across this computer and reachable Connect computers, busy-thread
// skipping, rights checks, confirmation copy, and end-to-end store actions
// against the stand-in.

import { describe, expect, it, vi } from "vitest";

import {
  fleetBusyNote,
  fleetConfirmTitle,
  fleetProvidersSummary,
  type FleetProvidersInput,
} from "./fleetproviders";
import type { MachineState } from "./machines";
import { openWithOthers, switches, until } from "./others.fixture";
import type { MachineInfo, ProviderVersion } from "./types";

vi.setConfig({ testTimeout: 30_000 });

const PROVIDERS = [
  { id: "claude", name: "Claude Code" },
  { id: "codex", name: "Codex" },
  { id: "antigravity", name: "Antigravity" },
];

const claudeBehind: ProviderVersion = {
  provider: "claude",
  installed: "2.1.337",
  newest: "2.1.340",
  update: { command: "claude update", kind: "native" },
  busy: false,
  idle_threads: 1,
};

const codexCurrent: ProviderVersion = {
  provider: "codex",
  installed: "0.170.0",
  newest: "0.170.0",
  update: { command: "npm install -g @openai/codex@latest", kind: "npm" },
  busy: false,
};

const codexBehind: ProviderVersion = {
  provider: "codex",
  installed: "0.169.0",
  newest: "0.170.0",
  update: { command: "npm install -g @openai/codex@latest", kind: "npm" },
  busy: false,
};

const codexNotInstalled: ProviderVersion = {
  provider: "codex",
  installed: null,
  newest: null,
  install: {
    command: "curl -fsSL https://chatgpt.com/codex/install.sh | sh",
    from: "https://chatgpt.com/codex/install.sh",
    lands: "~/.local/bin",
  },
};

function makeMachineInfo(id: string, name: string, more: Partial<MachineInfo> = {}): MachineInfo {
  return {
    id,
    name,
    here: false,
    online: true,
    last_seen: null,
    reach: "up",
    why: null,
    copy: false,
    closed: false,
    reading: "machine",
    capabilities: ["provider_updates", "provider_install"],
    version: "1.9.3",
    ...more,
  };
}

function makeMachineState(info: MachineInfo): MachineState {
  return {
    id: info.id,
    name: info.name,
    online: info.online,
    reach: info.reach,
    why: info.why ?? null,
    copy: info.copy ?? false,
    closed: info.closed ?? false,
    reading: info.reading,
    stopped: null,
    capabilities: [...info.capabilities],
    version: info.version,
    accounts: [],
    catalog: [],
    profiles: [],
    elsewhere: null,
    defaults: null,
    ready: true,
    connection: 1,
    draft: {
      project: null,
      noProject: false,
      target: null,
      profile: null,
      account: null,
      permission: "accept_edits",
      isolation: "auto",
    },
    recent: [],
  };
}

function baseInput(overrides: Partial<FleetProvidersInput> = {}): FleetProvidersInput {
  return {
    hereName: "This PC",
    atComputer: true,
    canLookForVersions: true,
    localVersions: {},
    localRuns: {},
    connectMachines: [],
    machines: {},
    programsThere: {},
    rights: "everything",
    providers: PROVIDERS,
    ...overrides,
  };
}

describe("fleetProvidersSummary", () => {
  it("lists local computer first, then reachable remote computers supporting provider_updates", () => {
    const hereInfo = makeMachineInfo("m-here", "Workstation", { here: true });
    const serverInfo = makeMachineInfo("m-server", "Build Server");
    const offlineInfo = makeMachineInfo("m-off", "Laptop", { online: false, reach: "off", reading: null });
    const copyInfo = makeMachineInfo("m-copy", "Closed Box", { closed: true, reading: "copy" });
    const oldInfo = makeMachineInfo("m-old", "Legacy PC", { capabilities: [] });

    const summary = fleetProvidersSummary(
      baseInput({
        hereName: "Workstation",
        localVersions: { codex: codexCurrent, claude: claudeBehind },
        connectMachines: [hereInfo, serverInfo, offlineInfo, copyInfo, oldInfo],
        machines: {
          "m-server": makeMachineState(serverInfo),
          "m-off": makeMachineState(offlineInfo),
          "m-copy": makeMachineState(copyInfo),
          "m-old": makeMachineState(oldInfo),
        },
        programsThere: {
          "m-server": {
            versions: {
              codex: codexNotInstalled,
              claude: { ...claudeBehind, installed: "2.1.320" },
              antigravity: { provider: "antigravity", installed: "1.5.17", newest: null },
            },
            runs: {},
          },
        },
      }),
    );

    expect(summary.machines.map((m) => ({ id: m.id, name: m.name, here: m.here, reachable: m.reachable }))).toEqual([
      { id: null, name: "Workstation", here: true, reachable: true },
      { id: "m-server", name: "Build Server", here: false, reachable: true },
    ]);
    // Ordered by catalog order; uninstalled Codex is excluded on server.
    expect(summary.machines[0]!.items.map((item) => item.provider)).toEqual(["claude", "codex"]);
    expect(summary.machines[1]!.items.map((item) => item.provider)).toEqual(["claude", "antigravity"]);

    expect(summary.updatableTargets).toEqual([
      {
        machineId: null,
        machineName: "Workstation",
        provider: "claude",
        label: "Claude Code",
        installed: "2.1.337",
        newest: "2.1.340",
        command: "claude update",
        idleThreads: 1,
      },
      {
        machineId: "m-server",
        machineName: "Build Server",
        provider: "claude",
        label: "Claude Code",
        installed: "2.1.320",
        newest: "2.1.340",
        command: "claude update",
        idleThreads: 1,
      },
    ]);
    expect(summary.busyCount).toBe(0);
    expect(summary.anyRunning).toBe(false);
  });

  it("skips programs in use by a working thread and counts them in busyCount", () => {
    const busyClaude: ProviderVersion = {
      ...claudeBehind,
      in_use: "Claude Code is working in a thread. Update it when the thread has finished.",
    };
    const summary = fleetProvidersSummary(
      baseInput({
        localVersions: { claude: busyClaude, codex: codexBehind },
      }),
    );

    expect(summary.busyCount).toBe(1);
    expect(summary.updatableTargets.map((t) => t.provider)).toEqual(["codex"]);
    expect(summary.machines[0]!.items[0]!.inUse).toContain("working in a thread");
    expect(fleetBusyNote(summary.busyCount)).toBe("1 updatable program is in use by a working thread and will be skipped.");
    expect(fleetBusyNote(2)).toBe("2 updatable programs are in use by working threads and will be skipped.");
    expect(fleetBusyNote(0)).toBeNull();
  });

  it("tracks running updates from both UpdateRun and version.busy and excludes them from updatableTargets", () => {
    const serverInfo = makeMachineInfo("m-server", "Server");
    const summary = fleetProvidersSummary(
      baseInput({
        localVersions: { claude: claudeBehind, codex: { ...codexBehind, busy: true } },
        localRuns: { claude: { lines: ["Updating…"], end: null } },
        connectMachines: [serverInfo],
        machines: { "m-server": makeMachineState(serverInfo) },
        programsThere: {
          "m-server": {
            versions: { codex: codexBehind },
            runs: { codex: { lines: [], end: { ok: false, text: "The update did not work." } } },
          },
        },
      }),
    );

    expect(summary.anyRunning).toBe(true);
    expect(summary.machines[0]!.items[0]!.running).toBe(true);
    expect(summary.machines[0]!.items[1]!.running).toBe(true);
    // Remote codex run already ended, so it is eligible to retry.
    expect(summary.machines[1]!.items[0]!.running).toBe(false);
    expect(summary.machines[1]!.items[0]!.runEnd).toEqual({ ok: false, text: "The update did not work." });
    expect(summary.updatableTargets.map((t) => `${t.machineId}:${t.provider}`)).toEqual(["m-server:codex"]);
  });

  it("excludes remote updatable targets when device rights are look-only or remote lacks provider_install", () => {
    const serverInfo = makeMachineInfo("m-server", "Server");
    const olderRemote = makeMachineInfo("m-old-upd", "Older PC", { capabilities: ["provider_updates"] });

    const lookOnly = fleetProvidersSummary(
      baseInput({
        localVersions: { claude: claudeBehind },
        connectMachines: [serverInfo],
        machines: { "m-server": makeMachineState(serverInfo) },
        programsThere: { "m-server": { versions: { codex: codexBehind }, runs: {} } },
        rights: "look",
      }),
    );
    expect(lookOnly.machines).toHaveLength(2);
    expect(lookOnly.machines[1]!.canAct).toBe(false);
    // Local PC is still updatable; remote PC is read-only.
    expect(lookOnly.updatableTargets.map((t) => `${t.machineId ?? "here"}:${t.provider}`)).toEqual(["here:claude"]);

    // When rights are look-only and no cached remote snapshot exists, omit the remote row
    // instead of showing a perpetual loading state.
    const lookOnlyUnloaded = fleetProvidersSummary(
      baseInput({
        localVersions: { claude: claudeBehind },
        connectMachines: [serverInfo],
        machines: { "m-server": makeMachineState(serverInfo) },
        programsThere: {},
        rights: "look",
      }),
    );
    expect(lookOnlyUnloaded.machines.map((m) => m.id)).toEqual([null]);

    const withoutInstallCap = fleetProvidersSummary(
      baseInput({
        atComputer: false,
        canLookForVersions: false,
        connectMachines: [olderRemote],
        machines: { "m-old-upd": makeMachineState(olderRemote) },
        programsThere: { "m-old-upd": { versions: { codex: codexBehind }, runs: {} } },
        rights: "everything",
      }),
    );
    expect(withoutInstallCap.machines).toHaveLength(1);
    expect(withoutInstallCap.machines[0]!.canAct).toBe(false);
    expect(withoutInstallCap.updatableTargets).toEqual([]);
  });

  it("formats confirmation titles for single and multiple targets", () => {
    expect(
      fleetConfirmTitle([
        {
          machineId: null,
          machineName: "This PC",
          provider: "claude",
          label: "Claude Code",
          installed: "2.1.337",
          newest: "2.1.340",
          command: "claude update",
          idleThreads: 0,
        },
      ]),
    ).toBe("Update Claude Code?");
    expect(
      fleetConfirmTitle([
        {
          machineId: "m-server",
          machineName: "Server",
          provider: "claude",
          label: "Claude Code",
          installed: "2.1.320",
          newest: "2.1.340",
          command: "claude update",
          idleThreads: 0,
        },
      ]),
    ).toBe("Update Claude Code on Server?");
    expect(
      fleetConfirmTitle([
        {
          machineId: null,
          machineName: "This PC",
          provider: "codex",
          label: "Codex",
          installed: "0.169.0",
          newest: "0.170.0",
          command: "npm install -g @openai/codex@latest",
          idleThreads: 0,
        },
        {
          machineId: "m-server",
          machineName: "Server",
          provider: "claude",
          label: "Claude Code",
          installed: "2.1.320",
          newest: "2.1.340",
          command: "claude update",
          idleThreads: 0,
        },
      ]),
    ).toBe("Update 2 AI programs?");
  });
});

describe("fleet provider store actions against the stand-in", () => {
  it("checks all reachable machines and updates eligible targets while skipping busy local programs", async () => {
    const { store, mock, asked } = await openWithOthers();
    const server = mock.MOCK_SERVER;

    await store.checkAllFleetProviders(true);

    const versionAsks = asked.filter((entry) => typeof entry.req === "object" && "provider_versions" in entry.req);
    expect(versionAsks).toContainEqual({ req: { provider_versions: { fresh: true } }, machine: null });
    expect(versionAsks).toContainEqual({ req: { provider_versions: { fresh: true } }, machine: server });

    const s = store.getState();
    const summary = fleetProvidersSummary({
      hereName: store.hereName(s),
      atComputer: true,
      canLookForVersions: store.can(s, "provider_updates"),
      localVersions: s.providerVersions,
      localRuns: s.providerUpdates,
      connectMachines: s.connect?.machines,
      machines: s.machines,
      programsThere: s.programsThere,
      rights: s.connect?.rights ?? null,
      providers: s.info?.providers ?? [],
    });

    // In mock: local Claude Code is in_use by active thread t3; local Codex and Server Claude Code are updatable.
    expect(summary.busyCount).toBe(1);
    expect(summary.updatableTargets.map((t) => `${t.machineId ?? "here"}:${t.provider}`)).toEqual([
      "here:codex",
      `${server}:claude`,
    ]);

    // Also pass busy local Claude explicitly to verify updateAllFleetProviders re-checks and skips it safely.
    await store.updateAllFleetProviders([
      { machineId: null, provider: "claude" },
      ...summary.updatableTargets,
    ]);

    const updateAsks = asked.filter((entry) => typeof entry.req === "object" && "provider_update" in entry.req);
    expect(updateAsks).toEqual([
      { req: { provider_update: { provider: "codex" } }, machine: null },
      { req: { provider_update: { provider: "claude" } }, machine: server },
    ]);

    await until(
      () =>
        store.getState().providerUpdates.codex?.end != null &&
        store.getState().programsThere[server]?.runs.claude?.end != null,
      "fleet updates never ended",
      10_000,
    );
    expect(store.getState().providerUpdates.codex?.end?.ok).toBe(true);
    expect(store.getState().programsThere[server]?.runs.claude?.end?.ok).toBe(true);
  });

  it("refuses remote updates when rights switch to look-only", async () => {
    const { store, mock, asked } = await openWithOthers();
    const server = mock.MOCK_SERVER;
    await store.checkAllFleetProviders(true);
    switches().rights("look");
    await until(() => store.getState().connect?.rights === "look", "rights never changed");

    await store.updateAllFleetProviders([{ machineId: server, provider: "claude" }]);
    const remoteUpdates = asked.filter(
      (entry) => entry.machine === server && typeof entry.req === "object" && "provider_update" in entry.req,
    );
    expect(remoteUpdates).toEqual([]);
  });

  it("does not query remote provider_versions when rights are look-only", async () => {
    const { store, mock, asked } = await openWithOthers();
    const server = mock.MOCK_SERVER;
    switches().rights("look");
    await until(() => store.getState().connect?.rights === "look", "rights never changed");

    const beforeCount = asked.length;
    await store.loadProgramsThere(server, true);
    await store.checkAllFleetProviders(true);

    const after = asked.slice(beforeCount);
    const remoteVersionAsks = after.filter(
      (entry) => entry.machine === server && typeof entry.req === "object" && "provider_versions" in entry.req,
    );
    expect(remoteVersionAsks).toEqual([]);
    const localVersionAsks = after.filter(
      (entry) => entry.machine === null && typeof entry.req === "object" && "provider_versions" in entry.req,
    );
    expect(localVersionAsks).toEqual([{ req: { provider_versions: { fresh: true } }, machine: null }]);
  });
});
