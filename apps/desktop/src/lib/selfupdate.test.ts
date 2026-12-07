import { describe, expect, it } from "vitest";

import {
  autoUpdateOn,
  isNewerVersion,
  localUpdateSummary,
  machineUpdateView,
  newestKnownVersion,
  SELF_UPDATE,
} from "./selfupdate";
import type { MachineInfo, OctetUpdateStatus, Settings } from "./types";

function machine(overrides: Partial<MachineInfo> = {}): MachineInfo {
  return {
    id: "m1",
    name: "Server",
    online: true,
    version: "1.8.0",
    capabilities: [SELF_UPDATE],
    last_seen: null,
    here: false,
    reach: "up",
    why: null,
    copy: false,
    closed: false,
    reading: "machine",
    ...overrides,
  };
}

describe("selfupdate", () => {
  it("compares versions cleanly", () => {
    expect(isNewerVersion("1.9.0", "1.8.0")).toBe(true);
    expect(isNewerVersion("v2.0.0", "1.9.9")).toBe(true);
    expect(isNewerVersion("1.8.0", "1.8.0")).toBe(false);
    expect(isNewerVersion("1.7.9", "1.8.0")).toBe(false);
    expect(isNewerVersion("1.9.0", "1.9.0-rc1")).toBe(true);
    expect(isNewerVersion("1.9.0-rc1", "1.9.0")).toBe(false);
    expect(isNewerVersion(null, "1.8.0")).toBe(false);
  });

  it("defaults auto_update to on when omitted", () => {
    expect(autoUpdateOn(null)).toBe(true);
    expect(autoUpdateOn({} as Settings)).toBe(true);
    expect(autoUpdateOn({ auto_update: true } as Settings)).toBe(true);
    expect(autoUpdateOn({ auto_update: false } as Settings)).toBe(false);
  });

  it("offers Update for an online machine behind the latest release", () => {
    const status: OctetUpdateStatus = { current: "1.8.0", available: "1.9.0", installed: null, phase: "idle" };
    const view = machineUpdateView(machine(), undefined, status, "everything");
    expect(view.action).toBe("update");
    expect(view.buttonLabel).toBe("Update to 1.9.0");
    expect(view.canAct).toBe(true);
    expect(view.summary).toContain("1.9.0 is available");
  });

  it("offers Restart when a newer version is already installed on disk", () => {
    const status: OctetUpdateStatus = { current: "1.8.0", available: "1.9.0", installed: "1.9.0", phase: "idle" };
    const view = machineUpdateView(machine(), undefined, status, "everything");
    expect(view.action).toBe("restart");
    expect(view.buttonLabel).toBe("Restart into 1.9.0");
    expect(view.summary).toContain("ready to restart");
  });

  it("hides Update and says why for look-only devices", () => {
    const status: OctetUpdateStatus = { current: "1.8.0", available: "1.9.0", installed: null, phase: "idle" };
    const view = machineUpdateView(machine(), undefined, status, "look");
    expect(view.action).toBe("none");
    expect(view.canCheck).toBe(true);
    expect(view.canAct).toBe(false);
    expect(view.summary).toContain("may only look");
  });

  it("gives a plain one-time instruction for older engines without self_update", () => {
    const old = machine({ capabilities: ["terminals"], version: "1.7.0" });
    const view = machineUpdateView(old, undefined, undefined, "everything", "1.9.0");
    expect(view.tooOld).toBe(true);
    expect(view.action).toBe("none");
    expect(view.available).toBe("1.9.0");
    expect(view.summary).toContain("Run octet update on Server once");
  });

  it("explains offline and closed computers clearly", () => {
    const off = machineUpdateView(machine({ online: false, reach: "off", reading: null }), undefined, undefined, "everything");
    expect(off.action).toBe("none");
    expect(off.summary).toContain("Offline");
    expect(off.summary).toContain("automatically");

    const closed = machineUpdateView(
      machine({ online: true, closed: true, reading: "copy" }),
      undefined,
      undefined,
      "everything",
    );
    expect(closed.action).toBe("none");
    expect(closed.summary).toContain("Closed to other devices");
  });

  it("spots the newest version across local and remote computers", () => {
    const newest = newestKnownVersion(
      "1.8.0",
      null,
      { m1: { current: "1.8.0", available: "1.9.0", phase: "idle" } },
      [machine({ version: "1.8.0" })],
    );
    expect(newest).toBe("1.9.0");
  });

  it("formats local ready-to-restart state distinctly from install", () => {
    const ready = localUpdateSummary(
      { current: "1.8.0", available: "1.9.0", installed: "1.9.0", phase: "idle" },
      { available: "1.9.0", phase: "idle", problem: null, checkedNow: false },
      "default",
    );
    expect(ready.buttonLabel).toBe("Restart into 1.9.0");
    expect(ready.summary).toContain("already installed");
  });
});
