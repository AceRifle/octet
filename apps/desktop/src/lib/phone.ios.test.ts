import { describe, expect, it, vi } from "vitest";

import type { Backend } from "./bridge";
import { onIos, onPhone, phoneBackend } from "./phone";
import { micProblem } from "./voice";

function fakeProgram() {
  const appUpdateHeld = vi.fn(async () => "9.9.9");
  const program = {
    appInfo: async () => ({
      version: "1.7.3",
      home: null,
      providers: [],
      phone: true,
      phone_os: "ios" as const,
    }),
    appUpdateHeld,
    appUpdateFetch: async () => "9.9.9",
    connectInfo: async () => ({ joined: null, state: "off", error: null, machines: [], rights: "act", approval: false, public: false }),
    listen: async () => undefined,
  } as unknown as Backend;
  return { program, appUpdateHeld };
}

describe("iOS phone mode", () => {
  it("identifies iOS, skips Android APK update checks, and shows iOS microphone guidance", async () => {
    const { program, appUpdateHeld } = fakeProgram();
    const layer = phoneBackend(program, {
      version: "1.7.3",
      home: null,
      providers: [],
      phone: true,
      phone_os: "ios",
    });
    expect(onPhone()).toBe(true);
    expect(onIos()).toBe(true);
    expect(await layer.updateCheck(true)).toBeNull();
    expect(appUpdateHeld).not.toHaveBeenCalled();
    expect(micProblem("NotAllowedError", true)).toContain("iOS is not letting Octet use the microphone");

    // Switching back to Android restores Android behavior.
    const androidLayer = phoneBackend(program, {
      version: "1.7.3",
      home: null,
      providers: [],
      phone: true,
      phone_os: "android",
    });
    expect(onIos()).toBe(false);
    expect(await androidLayer.updateCheck(true)).toBe("9.9.9");
    expect(appUpdateHeld).toHaveBeenCalledTimes(1);
    expect(micProblem("NotAllowedError", true)).toContain("Android is not letting Octet use the microphone");
  });
});
