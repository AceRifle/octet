// Octet self-update flows: automatic updates toggle, local ready-to-restart,
// checking and updating other Connect computers from Settings → Updates and
// Settings → Connect, older engines without `self_update`, and look-only rights.

import { describe, expect, it, vi } from "vitest";

import { openWithOthers, switches, until } from "./others.fixture";

vi.setConfig({ testTimeout: 30_000 });

type SelfUpdateSwitches = ReturnType<typeof switches> & {
  selfUpdate: (target: "local" | "server", patch: Record<string, unknown>) => unknown;
  selfUpdateFails: (reason: string | null) => string;
};

function mockSwitches(): SelfUpdateSwitches {
  return switches() as SelfUpdateSwitches;
}

async function renderSettingsTab(store: typeof import("./store"), tab: "updates" | "connect"): Promise<string> {
  vi.stubGlobal("self", globalThis);
  store.openSettings(tab);
  const React = await import("react");
  const { renderToString } = await import("react-dom/server");
  const { SettingsView } = await import("../components/SettingsView");
  return renderToString(React.createElement(SettingsView))
    .replace(/&#x27;/g, "'")
    .replace(/<!-- -->/g, "")
    .replace(/<[^>]+>/g, " ")
    .replace(/\s+/g, " ");
}

describe("Octet self-update and updating other computers", () => {
  it("shows Other computers in Settings → Updates, updates Server remotely, and toggles auto_update", async () => {
    const { store, mock, asked } = await openWithOthers();
    const server = mock.MOCK_SERVER;

    // Auto-update defaults to on and can be switched off and back on.
    expect(store.getState().settings?.auto_update).toBe(true);
    await store.changeSettings({ auto_update: false });
    expect(store.getState().settings?.auto_update).toBe(false);
    await store.changeSettings({ auto_update: true });
    expect(store.getState().settings?.auto_update).toBe(true);

    // Announce a newer version on Server.
    mockSwitches().selfUpdate("server", { available: "0.4.0", installed: null, phase: "idle" });
    await until(() => store.getState().selfUpdates[server]?.available === "0.4.0", "Server update status never arrived");

    const updatesText = await renderSettingsTab(store, "updates");
    expect(updatesText).toContain("Update Octet automatically");
    expect(updatesText).toContain("Other computers");
    expect(updatesText).toContain("Server");
    expect(updatesText).toContain("Update to 0.4.0");
    expect(updatesText).toContain("Android phones get new versions through Connect");

    // Settings → Connect also shows Server's Octet version and Update button inline.
    const connectText = await renderSettingsTab(store, "connect");
    expect(connectText).toContain("Octet 0.3.0");
    expect(connectText).toContain("Update to 0.4.0");

    // Update Server from this PC (via Update all / per-computer action).
    await store.updateAllOtherMachines();
    expect(asked.some((entry) => typeof entry.req === "object" && "octet_update" in entry.req && entry.machine === server)).toBe(true);

    // Mock Server restarts onto 0.4.0 and comes back up-to-date.
    await until(() => store.getState().selfUpdates[server]?.current === "0.4.0", "Server never finished updating to 0.4.0", 5_000);
    expect(store.getState().selfUpdates[server]?.available).toBeNull();
    expect(store.getState().connect?.machines.find((m) => m.id === server)?.version).toBe("0.4.0");

    const afterText = await renderSettingsTab(store, "updates");
    expect(afterText).toContain("Server 0.4.0");
    expect(afterText).toContain("Up to date");
  });

  it("shows Restart into version when a background auto-update is already installed on this PC", async () => {
    const { store } = await openWithOthers();
    mockSwitches().selfUpdate("local", { available: "0.4.0", installed: "0.4.0", phase: "idle" });
    await until(() => store.getState().update.installed === "0.4.0", "local installed status never synced");

    const updatesText = await renderSettingsTab(store, "updates");
    expect(updatesText).toContain("Restart into 0.4.0");
    expect(updatesText).toContain("already installed");
  });

  it("respects look-only rights and explains older engines without self_update", async () => {
    const { store, mock, asked } = await openWithOthers();
    const server = mock.MOCK_SERVER;

    // Show Laptop (older engine without self_update) and Workshop (closed).
    mockSwitches().others(true);
    mockSwitches().laptop("on");
    await until(() => (store.getState().connect?.machines.length ?? 0) >= 3, "other machines never appeared");

    mockSwitches().selfUpdate("server", { available: "0.4.0", installed: null, phase: "idle" });
    await until(() => store.getState().selfUpdates[server]?.available === "0.4.0", "Server update status never arrived");

    // Laptop is online without `self_update`: shows plain one-time update hint.
    const textAll = await renderSettingsTab(store, "updates");
    expect(textAll).toContain("Run octet update on Laptop once");

    // Look-only: still sees Server's available update, cannot click Update all.
    mockSwitches().rights("look");
    await until(() => store.getState().connect?.rights === "look", "rights never changed to look");
    await store.updateAllOtherMachines();
    expect(asked.some((entry) => typeof entry.req === "object" && "octet_update" in entry.req)).toBe(false);

    const textLook = await renderSettingsTab(store, "updates");
    expect(textLook).toContain("may only look");
    expect(textLook).not.toContain("Update to 0.4.0");
  });

  it("surfaces an update error cleanly without getting stuck", async () => {
    const { store, mock } = await openWithOthers();
    const server = mock.MOCK_SERVER;

    mockSwitches().selfUpdate("server", { available: "0.4.0", installed: null, phase: "idle" });
    await until(() => store.getState().selfUpdates[server]?.available === "0.4.0", "Server update never arrived");

    mockSwitches().selfUpdateFails("Signature verification failed.");
    await store.updateMachineOctet(server);

    expect(store.getState().selfUpdates[server]?.phase).toBe("idle");
    expect(store.getState().selfUpdates[server]?.error).toBe("Signature verification failed.");
    const text = await renderSettingsTab(store, "updates");
    expect(text).toContain("Signature verification failed.");
  });
});
