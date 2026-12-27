// Store + mock engine integration tests for Computer Use: status loading,
// opt-in toggle, window listing & exclusions, live preview frame streaming with
// backpressure acknowledgements, Take Over & direct input (never kept in state),
// Pause / Hand Back / Emergency Stop, RevokeApp / RevokeAll, Sandbox start/stop,
// side-pane mutual exclusion, selector reference stability, remote machine
// restrictions, and look-only device enforcement.

import { afterEach, describe, expect, it, vi } from "vitest";

import { canUseComputerControl, computerBanner, holderSummary } from "./computer";
import { kindOf, openWithOthers, switches, tick, until, type Page } from "./others.fixture";
import type { ComputerFrame } from "./store";

vi.setConfig({ testTimeout: 20_000 });

interface ComputerMockSwitches {
  computerAiActive(thread: string, app?: string): string;
  computerServer(enabled: boolean, remoteAllowed: boolean): string;
}

const computerMock = () => (globalThis as unknown as { octetMock: ComputerMockSwitches }).octetMock;

const activeFollows: { page: Page; thread: string }[] = [];
afterEach(() => {
  for (const { page, thread } of activeFollows.splice(0)) {
    page.store.unfollowComputer(thread);
  }
});

describe("Computer Use store + mock engine flow", () => {
  it("provides Object.is-stable selectors and reports computer_use capability", async () => {
    const page = await openWithOthers();
    const { store, mock } = page;
    const state = store.getState();

    expect(store.canComputerUse(state)).toBe(true);
    expect(store.canComputerUse(state, "t3")).toBe(true);
    expect(store.canComputerUse(state, "s2")).toBe(true);
    expect(store.canComputerUse(state, mock.MOCK_SERVER)).toBe(true);

    // Unloaded thread/machine selectors return module-level stable references.
    const a = store.computerOf(state, "t3");
    const b = store.computerOf(state, "t3");
    expect(Object.is(a, store.NO_COMPUTER)).toBe(true);
    expect(Object.is(a, b)).toBe(true);
    expect(Object.is(a.windows, store.EMPTY_COMPUTER_WINDOWS)).toBe(true);
    expect(store.computerStatusOf(state)).toBeNull();
    expect(store.computerStatusOf(state, mock.MOCK_SERVER)).toBeNull();
  });

  it("loads status (off by default), toggles Computer Use on/off, and lists visible/excluded windows", async () => {
    const page = await openWithOthers();
    const { store } = page;

    const initial = await store.loadComputerStatus();
    expect(initial).not.toBeNull();
    expect(initial!.enabled).toBe(false);
    expect(initial!.remote_allowed).toBe(false);
    expect(initial!.mode).toBe("scoped");
    expect(initial!.os).toBe("windows");
    expect(initial!.accessibility_ready).toBe(true);
    expect(initial!.screen_capture_ready).toBe(true);
    expect(initial!.input_ready).toBe(true);
    expect(initial!.sandbox_backends).toEqual(["virtual_desktop", "windows_sandbox", "docker_desktop"]);
    expect(store.computerStatusOf(store.getState())).toEqual(initial);

    // Enable Computer Use via engine settings (strictly per-machine).
    await store.changeSettings({
      ...store.getState().settings!,
      computer_use: true,
      computer_use_mode: "virtual_desktop",
      computer_excluded_apps: ["Calculator"],
    });
    await until(() => store.getState().settings?.computer_use === true, "computer_use setting did not update");

    const updated = await store.loadComputerStatus();
    expect(updated!.enabled).toBe(true);
    expect(updated!.mode).toBe("virtual_desktop");

    // Window listing filters excluded apps and respects includeVirtual.
    const desktopWindows = await store.loadComputerWindows("t3", false);
    expect(desktopWindows.map((w) => w.app)).toEqual(["Notepad"]);
    expect(desktopWindows[0]!.approved).toBe(true);
    expect(store.computerOf(store.getState(), "t3").windows.map((w) => w.id)).toEqual(["w-notepad"]);

    const withVirtual = await store.loadComputerWindows("t3", true);
    expect(withVirtual.map((w) => w.app)).toEqual(["Notepad", "Figma"]);
    expect(withVirtual.find((w) => w.app === "Figma")?.virtual_desktop).toBe(true);
  });

  it("streams live preview frames with backpressure acks and never keeps frame data in store state", async () => {
    const page = await openWithOthers();
    const { store } = page;

    await store.changeSettings({ ...store.getState().settings!, computer_use: true });
    await until(() => store.getState().settings?.computer_use === true, "computer_use did not turn on");

    const frames: ComputerFrame[] = [];
    const unsubscribe = store.onComputerFrame((frame) => {
      if (frame.thread === "t3") frames.push(frame);
    });
    activeFollows.push({ page, thread: "t3" });

    expect(await store.followComputer("t3", 960, 600, "w-notepad")).toBe(true);
    await until(() => frames.length === 1, "first live Computer Use frame never arrived");
    expect(frames[0]!.mime).toBe("image/png");
    expect(frames[0]!.window).toBe("w-notepad");
    expect(frames[0]!.width).toBe(960);
    expect(frames[0]!.height).toBe(600);
    expect(frames[0]!.data.length).toBeGreaterThan(20);

    // Without acknowledging frame 1, backpressure holds frame 2.
    await tick(80);
    expect(frames.length).toBe(1);

    // Frame base64 bytes must never be stored in store state.
    expect(JSON.stringify(store.getState())).not.toContain(frames[0]!.data);

    // Acknowledging frame 1 unlocks frame 2 with a strictly higher sequence number.
    store.ackComputerFrame("t3", frames[0]!.seq);
    await until(() => frames.length === 2, "second frame did not arrive after ack");
    expect(frames[1]!.seq).toBeGreaterThan(frames[0]!.seq);

    // Unfollowing stops further frames even if acknowledged.
    store.unfollowComputer("t3");
    store.ackComputerFrame("t3", frames[1]!.seq);
    await tick(80);
    expect(frames.length).toBe(2);
    expect(page.asked.filter(({ req }) => kindOf(req) === "computer_unfollow")).toHaveLength(1);
    unsubscribe();
  });

  it("enforces Take Over before input, forwards input without storing secrets, and handles Pause / Hand Back / Emergency Stop", async () => {
    const page = await openWithOthers();
    const { store } = page;

    await store.changeSettings({ ...store.getState().settings!, computer_use: true });
    await until(() => store.getState().settings?.computer_use === true, "computer_use did not turn on");

    // Simulate AI actively controlling Notepad on busy thread t3.
    computerMock().computerAiActive("t3", "Notepad");
    await until(() => store.computerOf(store.getState(), "t3").state?.holder === "ai", "AI lock state not received");
    await until(() => store.getState().computerAlert?.active === true, "Computer Use alert banner did not activate");
    expect(computerBanner(store.getState().computerAlert)).toMatchObject({
      visible: true,
      title: "Computer Use active in Notepad",
      thread: "t3",
    });
    expect(holderSummary(store.computerOf(store.getState(), "t3").state)).toMatchObject({
      tone: "ai",
      label: "AI controlling Notepad",
    });

    // Input before taking over is refused and recorded as a pane problem.
    expect(await store.sendComputerInput("t3", "w-notepad", { kind: "click", x: 100, y: 80, button: "left", count: 1 })).toBe(false);
    expect(store.computerOf(store.getState(), "t3").problem).toBe("Take over Computer Use first.");

    // Take Over gives control to the user and clears the active AI alert banner.
    const taken = await store.controlComputer("t3", { action: "take_over" });
    expect(taken?.holder).toBe("user");
    await until(() => store.getState().computerAlert === null, "taking over did not clear active AI alert");
    expect(store.computerOf(store.getState(), "t3").problem).toBeNull();

    // Direct pointer and keyboard inputs succeed while user holds control.
    expect(await store.sendComputerInput("t3", "w-notepad", { kind: "click", x: 240, y: 120, button: "left", count: 1 })).toBe(true);
    expect(await store.sendComputerInput("t3", "w-notepad", { kind: "type", text: "super-secret-passcode-99" })).toBe(true);
    expect(await store.sendComputerInput("t3", "w-notepad", { kind: "key", key: "s", modifiers: ["ctrl"] })).toBe(true);
    // Typed text must NEVER enter store state.
    expect(JSON.stringify(store.getState())).not.toContain("super-secret-passcode-99");

    // Pause transitions to paused with reason.
    const paused = await store.controlComputer("t3", { action: "pause" });
    expect(paused?.holder).toBe("paused");
    expect(paused?.paused_reason).toBe("Paused by user.");

    // Hand Back on busy thread t3 returns control to AI and re-raises alert.
    const handedBack = await store.controlComputer("t3", { action: "hand_back" });
    expect(handedBack?.holder).toBe("ai");
    await until(() => store.getState().computerAlert?.active === true, "handing back to busy thread did not raise alert");

    // Emergency Stop from another thread immediately releases the lock and clears the alert.
    const stopped = await store.controlComputer("t1", { action: "emergency_stop" });
    expect(stopped?.holder).toBe("idle");
    expect(stopped?.lock_owner).toBeNull();
    await until(
      () => store.computerOf(store.getState(), "t3").state?.holder === "idle" && store.getState().computerAlert === null,
      "emergency stop did not clear lock and alert",
    );
  });

  it("supports RevokeApp and RevokeAll per thread and drops AI lock for revoked apps", async () => {
    const page = await openWithOthers();
    const { store } = page;

    await store.changeSettings({ ...store.getState().settings!, computer_use: true });
    await until(() => store.getState().settings?.computer_use === true, "computer_use did not turn on");

    const before = await store.loadComputerState("t3");
    expect(before?.approved_apps).toEqual(["Notepad", "Calculator"]);

    computerMock().computerAiActive("t3", "Notepad");
    await until(() => store.computerOf(store.getState(), "t3").state?.holder === "ai", "AI lock not active");

    // Revoking Notepad removes it from approved_apps and drops the active AI lock on Notepad.
    const afterOne = await store.controlComputer("t3", { action: "revoke_app", app: "notepad" });
    expect(afterOne?.approved_apps).toEqual(["Calculator"]);
    expect(afterOne?.holder).toBe("idle");
    await until(() => store.getState().computerAlert === null, "revoking active AI app did not clear alert");

    // Revoking all clears remaining approved apps.
    const afterAll = await store.controlComputer("t3", { action: "revoke_all" });
    expect(afterAll?.approved_apps).toEqual([]);
  });

  it("starts and stops sandbox backends and keeps status + thread state in sync", async () => {
    const page = await openWithOthers();
    const { store } = page;

    await store.changeSettings({ ...store.getState().settings!, computer_use: true });
    await until(() => store.getState().settings?.computer_use === true, "computer_use did not turn on");
    await store.loadComputerState("t3");

    const started = await store.controlComputerSandbox({
      action: "start",
      backend: "virtual_desktop",
      project_dir: "C:\\Users\\sam\\Projects\\shop-site",
      network: false,
      read_only_project: true,
    });
    expect(started?.sandbox_active).toBe(true);
    expect(started?.sandbox_backend).toBe("virtual_desktop");
    expect(started?.sandbox_display).toBe("OctetDesktop-1");
    expect(store.computerStatusOf(store.getState())?.sandbox_active).toBe(true);

    const stopped = await store.controlComputerSandbox({ action: "stop" });
    expect(stopped?.sandbox_active).toBe(false);
    expect(stopped?.sandbox_backend).toBeNull();
    expect(store.computerStatusOf(store.getState())?.sandbox_active).toBe(false);
  });

  it("keeps the Computer Use pane mutually exclusive with Browser, Review, Side Question, and Helpers panes", async () => {
    const page = await openWithOthers();
    const { store } = page;
    store.selectThread("t3");

    store.showBrowser(true);
    expect(store.getState().browsing).toBe(true);

    store.showComputer(true);
    expect(store.getState()).toMatchObject({
      computerOpen: true,
      browsing: false,
      reviewing: false,
      sideQuestionOpen: false,
      helpersPaneOpen: false,
    });

    store.setReviewing(true);
    expect(store.getState()).toMatchObject({ reviewing: true, computerOpen: false });

    store.showComputer(true);
    expect(store.getState()).toMatchObject({ computerOpen: true, reviewing: false });

    store.showSideQuestion(true);
    expect(store.getState()).toMatchObject({ sideQuestionOpen: true, computerOpen: false });

    store.showComputer(true);
    expect(store.getState()).toMatchObject({ computerOpen: true, sideQuestionOpen: false });

    store.showHelpersPane(true);
    expect(store.getState()).toMatchObject({ helpersPaneOpen: true, computerOpen: false });

    store.showComputer(true);
    expect(store.getState()).toMatchObject({ computerOpen: true, helpersPaneOpen: false });

    store.showBrowser(true);
    expect(store.getState()).toMatchObject({ browsing: true, computerOpen: false });

    // Toggle without argument switches Computer Use pane on then off.
    store.showComputer();
    expect(store.getState()).toMatchObject({ computerOpen: true, browsing: false });
    store.showComputer();
    expect(store.getState().computerOpen).toBe(false);
  });

  it("enforces remote opt-in and look-only device restrictions for remote Connect machines", async () => {
    const page = await openWithOthers();
    const { store, mock } = page;

    // Server has computer_use on, but computer_use_remote off.
    computerMock().computerServer(true, false);
    const serverStatusOff = await store.loadComputerStatus(mock.MOCK_SERVER);
    expect(serverStatusOff?.enabled).toBe(true);
    expect(serverStatusOff?.remote_allowed).toBe(false);
    expect(
      canUseComputerControl({ canAct: true, isRemoteMachine: true, status: serverStatusOff }),
    ).toMatchObject({ allowed: false });

    // Reading state and windows routes to Server and succeeds.
    const serverWindows = await store.loadComputerWindows("s2");
    expect(serverWindows.map((w) => w.app)).toEqual(["Text Editor"]);
    expect(page.asked.find(({ req }) => kindOf(req) === "computer_windows")?.machine).toBe(mock.MOCK_SERVER);

    // Take Over is refused when remote_allowed is off, while Pause & Emergency Stop stay available!
    expect(await store.controlComputer("s2", { action: "take_over" })).toBeNull();
    expect(store.computerOf(store.getState(), "s2").problem).toMatch(/Remote Computer Use control is switched off/);
    expect((await store.controlComputer("s2", { action: "pause" }))?.holder).toBe("paused");
    expect((await store.controlComputer("s2", { action: "emergency_stop" }))?.holder).toBe("idle");

    // Enabling remote_allowed on Server unlocks remote Take Over + input for a full-access device.
    computerMock().computerServer(true, true);
    const serverStatusOn = await store.loadComputerStatus(mock.MOCK_SERVER);
    expect(serverStatusOn?.remote_allowed).toBe(true);
    expect((await store.controlComputer("s2", { action: "take_over" }))?.holder).toBe("user");
    expect(await store.sendComputerInput("s2", "sw-editor", { kind: "click", x: 50, y: 50 })).toBe(true);

    // Switching this device to look-only allows watching/reading (Access::Look) and refuses all control/input/sandbox actions (Access::Act).
    switches().rights("look");
    await until(() => store.getState().connect?.rights === "look", "device rights did not change to look");
    expect(
      canUseComputerControl({ canAct: false, isRemoteMachine: true, status: serverStatusOn }),
    ).toMatchObject({ allowed: false });

    expect(await store.loadComputerStatus(mock.MOCK_SERVER)).not.toBeNull();
    expect(await store.loadComputerState("s2")).not.toBeNull();
    expect((await store.loadComputerWindows("s2")).length).toBe(1);
    activeFollows.push({ page, thread: "s2" });
    expect(await store.followComputer("s2", 640, 480)).toBe(true);

    // Control, input, and sandbox mutations are all refused for a look-only device.
    expect(await store.controlComputer("s2", { action: "take_over" })).toBeNull();
    expect(store.computerOf(store.getState(), "s2").problem).toMatch(/may only look/i);
    expect(await store.sendComputerInput("s2", "sw-editor", { kind: "click", x: 10, y: 10 })).toBe(false);
    expect(await store.controlComputerSandbox({ action: "start", backend: "virtual_desktop" }, mock.MOCK_SERVER)).toBeNull();
  });
});
