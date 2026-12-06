// A newer Octet for the phone, as the page in the phone app offers it: the
// phone's Connect keeps it, the phone's program fetches and checks it, and
// Android's installer asks the person. Each case is a page of its own against
// the stand-in playing the phone's program (`?phone`); the last one is a
// computer's page, where nothing of it changed.

import { describe, expect, it, vi } from "vitest";

import { openWithOthers } from "./others.fixture";
import { openPhone, outsideContract, phoneSwitches, tick, until } from "./phone.fixture";
import { ALLOW_FIRST, ANDROID_ASKS, UPDATES_THROUGH_CONNECT } from "./phone";

vi.setConfig({ testTimeout: 20_000 });

describe("a newer Octet for the phone", () => {
  it("is offered when Connect keeps one, comes with how far it is, and is handed to Android, which asks", async () => {
    const { store, used } = await openPhone("?phone&update");
    await until(() => store.getState().update.available === "0.4.0", "the update was never offered");
    expect(store.phoneUpdateBanner(store.getState().update)).toEqual({
      text: "Octet 0.4.0 is ready.",
      busy: false,
      buttons: true,
    });

    const seen: string[] = [];
    // What the banner said while it came (looked at often: each step of the stand-in takes 150 ms).
    const look = () => {
      const banner = store.phoneUpdateBanner(store.getState().update);
      if (banner !== null && seen.at(-1) !== banner.text) seen.push(banner.text);
    };
    const looking = setInterval(look, 5);
    await store.installUpdate();
    clearInterval(looking);
    look();
    // (How far is said once the first piece is there: at once, in the stand-in.)
    expect(seen[0]).toMatch(/^Getting Octet 0\.4\.0 from your Connect…( 0%)?$/);
    expect(seen).toContain("Getting Octet 0.4.0 from your Connect… 50%");
    expect(seen).toContain("Getting Octet 0.4.0 from your Connect… 100%");
    expect(seen.at(-1)).toBe(ANDROID_ASKS);
    expect(store.phoneUpdateBanner(store.getState().update)).toEqual({ text: ANDROID_ASKS, busy: false, buttons: false });
    expect(phoneSwitches().handed()).toBe("The update was handed to Android's installer 1 time.");

    // The person said no to Android and came back: offered again.
    store.probeConnect();
    expect(store.getState().update.phase).not.toBe("asked");
    await until(() => store.getState().update.phase === "idle", "the check never ended");
    expect(store.phoneUpdateBanner(store.getState().update)?.text).toBe("Octet 0.4.0 is ready.");

    // Later: gone for this version.
    store.dismissUpdate();
    expect(store.phoneUpdateBanner(store.getState().update)).toBeNull();
    expect(outsideContract(used)).toEqual([]);
  });

  it("says first that Android will ask whether Octet may install updates, and Install works again after", async () => {
    const { store } = await openPhone("?phone&update");
    await until(() => store.getState().update.available === "0.4.0", "the update was never offered");
    phoneSwitches().mayInstall(false);
    await store.installUpdate();
    expect(store.getState().update.phase).toBe("allow");
    expect(store.phoneUpdateBanner(store.getState().update)).toEqual({
      text: `Octet 0.4.0 is ready. ${ALLOW_FIRST}`,
      busy: false,
      buttons: true,
    });
    expect(phoneSwitches().handed()).toBe("The update was handed to Android's installer 1 time.");
    // Coming back from Android's settings leaves the sentence; Install again goes on.
    store.probeConnect();
    expect(store.getState().update.phase).toBe("allow");
    phoneSwitches().mayInstall(true);
    await store.installUpdate();
    expect(store.getState().update.phase).toBe("asked");
    expect(phoneSwitches().handed()).toBe("The update was handed to Android's installer 2 times.");
  });

  it("is put away by Later also while it says that Android will first ask, and nothing is handed over again", async () => {
    const { store } = await openPhone("?phone&update");
    await until(() => store.getState().update.available === "0.4.0", "the update was never offered");
    phoneSwitches().mayInstall(false);
    await store.installUpdate();
    expect(store.getState().update.phase).toBe("allow");
    expect(store.phoneUpdateBanner(store.getState().update)?.buttons).toBe(true);
    store.dismissUpdate();
    expect(store.phoneUpdateBanner(store.getState().update)).toBeNull();
    expect(store.getState().update.phase).toBe("idle");
    // Coming back to the app asks Connect again: still away, nothing handed over a second time.
    store.probeConnect();
    await until(() => store.getState().update.phase === "idle", "the check never ended");
    expect(store.phoneUpdateBanner(store.getState().update)).toBeNull();
    expect(phoneSwitches().handed()).toBe("The update was handed to Android's installer 1 time.");
  });

  it("installs nothing when the file is not Octet's, is cut short or Connect goes away, says why, and a second try works", async () => {
    const { store } = await openPhone("?phone&update");
    await until(() => store.getState().update.available === "0.4.0", "the update was never offered");
    const reasons = {
      signature: "The Octet 0.4.0 that came from your Connect is not signed by Octet, so it was not installed.",
      short: "The phone app that came from Connect was not the file Connect described, so it was thrown away. Try again.",
      gone: "The phone app stopped coming from Connect: Not connected to Connect right now. Try again; it goes on where it stopped.",
    } as const;
    for (const [how, why] of Object.entries(reasons)) {
      phoneSwitches().phoneAppFails(how as keyof typeof reasons);
      await store.installUpdate();
      const update = store.getState().update;
      expect(update.phase).toBe("idle");
      expect(update.problem).toBe(why);
      expect(store.phoneUpdateBanner(update)).toEqual({ text: `Octet 0.4.0 is ready. ${why}`, busy: false, buttons: true });
      expect(phoneSwitches().handed()).toBe("The update was handed to Android's installer 0 times.");
    }
    // Coming back to the app asks Connect again: why it did not work stays said.
    store.probeConnect();
    await tick(200);
    expect(store.getState().update.problem).toBe(reasons.gone);
    await store.installUpdate();
    expect(store.getState().update.phase).toBe("asked");
    expect(store.getState().update.problem).toBeNull();
    expect(phoneSwitches().handed()).toBe("The update was handed to Android's installer 1 time.");
  });

  it("goes ahead when Install is tapped while Connect is being asked (tapping the app asks it), and the answer does not undo it", async () => {
    const { store } = await openPhone("?phone&update");
    await until(() => store.getState().update.available === "0.4.0", "the update was never offered");
    // The tap brings the app to the front first: a check starts, then Install.
    store.probeConnect();
    expect(store.getState().update.phase).toBe("checking");
    await store.installUpdate();
    expect(store.getState().update.phase).toBe("asked");
    await tick(200);
    expect(store.getState().update.phase).toBe("asked");
    expect(phoneSwitches().handed()).toBe("The update was handed to Android's installer 1 time.");
  });

  it("is not offered when Connect keeps none, or only the phone's own version, and is asked again when the app comes to the front", async () => {
    const { store, used } = await openPhone();
    await tick(100);
    expect(store.getState().update.available).toBeNull();
    expect(store.phoneUpdateBanner(store.getState().update)).toBeNull();
    phoneSwitches().phoneApp("0.3.0");
    store.probeConnect();
    await tick(100);
    expect(store.getState().update.available).toBeNull();
    phoneSwitches().phoneApp("0.5.0");
    store.probeConnect();
    await until(() => store.getState().update.available === "0.5.0", "the newer one was never offered");
    // The phone asks no computer's updater.
    expect(used.has("updateCheck") || used.has("updateInstall")).toBe(false);
    expect(used.has("appUpdateHeld")).toBe(true);
    expect(outsideContract(used)).toEqual([]);
    expect(UPDATES_THROUGH_CONNECT).toBe("Updates come through your Connect.");
  });
});

describe("the banner on screen", () => {
  it("is drawn on a phone with Install and Later, and not the computer's", async () => {
    const { store } = await openPhone("?phone&update");
    await until(() => store.getState().update.available === "0.4.0", "the update was never offered");
    // (The terminal's library looks for `self` when it is loaded.)
    vi.stubGlobal("self", globalThis);
    const React = await import("react");
    const { renderToString } = await import("react-dom/server");
    const html = renderToString(React.createElement((await import("../App")).App)).replace(/<!-- -->/g, "");
    expect(html).toContain("Octet 0.4.0 is ready.");
    expect(html).toMatch(/>Install<\/button>/);
    expect(html).toMatch(/>Later<\/button>/);
    expect(html).not.toContain("Update available");
  });
});

describe("a computer", () => {
  it("is updated as before: its program's own check, never the phone's", async () => {
    const { store, api } = await openWithOthers();
    const called: string[] = [];
    for (const name of ["appUpdateHeld", "appUpdateFetch", "appUpdateCanInstall", "appUpdateInstall"] as const) {
      const call = api[name].bind(api);
      (api as unknown as Record<string, () => Promise<unknown>>)[name] = () => {
        called.push(name);
        return call();
      };
    }
    await store.checkForUpdate(true);
    const update = store.getState().update;
    expect(update.phase).toBe("idle");
    expect(update.progress).toBeNull();
    expect(update.checkedNow).toBe(true);
    store.probeConnect();
    await tick(50);
    expect(called).toEqual([]);
    // Later on a computer only puts the banner away, as before.
    const before = store.getState().update;
    store.dismissUpdate();
    expect(store.getState().update).toEqual({ ...before, dismissed: before.available });
  });
});
