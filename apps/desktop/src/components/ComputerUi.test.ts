import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { PERMANENT_EXCLUSIONS_SUMMARY } from "../lib/computer";
import type { ComputerState, ComputerStatus, ComputerWindow, Settings, ThreadSnapshot } from "../lib/types";
import type { State } from "../lib/store";

const harness = vi.hoisted(() => ({
  unstableSelectors: [] as string[],
  currentState: null as State | null,
  baseState: null as State | null,
}));

function setMockState(patch: Partial<State>): void {
  if (harness.baseState === null) throw new Error("mock state not initialized");
  harness.currentState = { ...harness.baseState, ...patch };
}

vi.mock("../lib/store", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../lib/store")>();
  harness.baseState = actual.getState();
  harness.currentState = harness.baseState;
  return {
    ...actual,
    getState(): State {
      return harness.currentState ?? actual.getState();
    },
    useStore<T>(select: (state: State) => T): T {
      const state = harness.currentState ?? actual.getState();
      const first = select(state);
      const second = select(state);
      if (!Object.is(first, second)) {
        harness.unstableSelectors.push(select.toString());
      }
      return first;
    },
  };
});

import { ComputerBanner } from "../App";
import { ComputerPane } from "./ComputerPane";
import { ComputerSettings } from "./ComputerSettings";

const SAMPLE_SETTINGS: Settings = {
  failover: false,
  notifications: true,
  keep_awake: true,
  keep_awake_on_ac_only: false,
  sub_agents: true,
  agent_models: {},
  computer_use: true,
  computer_use_mode: "scoped",
  computer_use_remote: false,
  computer_excluded_apps: ["Signal", "Keepass"],
};

const SAMPLE_STATUS: ComputerStatus = {
  enabled: true,
  remote_allowed: false,
  mode: "scoped",
  os: "windows",
  accessibility_ready: true,
  screen_capture_ready: true,
  input_ready: true,
  virtual_desktop_ready: true,
  sandbox_backends: ["virtual_desktop", "windows_sandbox"],
  missing_tools: [],
  permissions_hint: null,
  active_thread: null,
  active_app: null,
  sandbox_active: false,
  sandbox_backend: null,
  sandbox_display: null,
  sandbox_note: "Ready to launch a sandboxed desktop.",
};

const SAMPLE_WINDOW: ComputerWindow = {
  id: "w-notepad",
  app: "Notepad",
  exe: "notepad.exe",
  title: "notes.txt - Notepad",
  pid: 4242,
  bounds: { x: 0, y: 0, width: 1024, height: 768 },
  focused: true,
  minimized: false,
  virtual_desktop: false,
  approved: true,
  sentinel: null,
};

const SAMPLE_THREAD: ThreadSnapshot = {
  meta: {
    id: "t-cu",
    title: "Edit notes in Notepad",
    project_dir: "C:\\Users\\sam\\Projects\\demo",
    target: { provider: "claude", model: "claude-sonnet" },
    account: null,
    permission: "ask",
    status: "running",
    archived: false,
    parent: null,
    profile: null,
    agent: null,
    read_only: false,
    created_at: "2026-12-27T06:00:00Z",
    updated_at: "2026-12-27T06:05:00Z",
  },
  queue: [],
  usage: null,
};

function makeComputerState(overrides: Partial<ComputerState>): ComputerState {
  return {
    enabled: true,
    mode: "scoped",
    holder: "idle",
    active_window: SAMPLE_WINDOW,
    approved_apps: ["Notepad", "Calculator"],
    lock_owner: null,
    lock_owner_title: null,
    last_action: null,
    paused_reason: null,
    sandbox_active: false,
    sandbox_backend: null,
    sandbox_display: null,
    note: null,
    ...overrides,
  };
}

describe("Computer Use UI rendering and useStore selector stability", () => {
  beforeEach(() => {
    harness.unstableSelectors.length = 0;
    setMockState({});
  });

  it("ComputerBanner renders empty when idle and renders alert controls when active with zero unstable selectors", () => {
    setMockState({ computerAlert: null });
    const idleHtml = renderToStaticMarkup(createElement(ComputerBanner));
    expect(idleHtml).toBe("");
    expect(harness.unstableSelectors).toEqual([]);

    setMockState({
      computerAlert: {
        active: true,
        thread: "t-cu",
        app: "Notepad",
        message: "Typing release notes in Notepad",
        machine: null,
      },
    });
    const activeHtml = renderToStaticMarkup(createElement(ComputerBanner));
    expect(activeHtml).toContain('role="alert"');
    expect(activeHtml).toContain("Computer Use active in Notepad");
    expect(activeHtml).toContain("Typing release notes in Notepad");
    // On the local computer, there is no viewer pane to open — AI acts directly on screen.
    expect(activeHtml).not.toContain(">Open<");
    expect(activeHtml).toContain("Pause");
    expect(activeHtml).toContain("Emergency stop");
    expect(harness.unstableSelectors).toEqual([]);

    // Paused local session shows Resume and Emergency stop in the top banner.
    setMockState({
      computerAlert: null,
      computers: {
        "t-cu": {
          state: makeComputerState({
            holder: "paused",
            paused_reason: "Paused because Escape was pressed.",
          }),
          windows: [],
          heard: 1,
          problem: null,
        },
      },
    });
    const pausedHtml = renderToStaticMarkup(createElement(ComputerBanner));
    expect(pausedHtml).toContain("Computer Use paused");
    expect(pausedHtml).toContain("Paused because Escape was pressed.");
    expect(pausedHtml).toContain("Resume");
    expect(pausedHtml).toContain("Emergency stop");
    expect(harness.unstableSelectors).toEqual([]);

    // On a look-only Connect device viewing a remote machine, keep Open but hide Pause / Emergency stop.
    setMockState({
      connect: {
        joined: { address: "wss://connect.example", name: "Phone", device: "d-phone", machine: false },
        state: "up",
        why: null,
        rights: "look",
        hub: false,
        machines: [],
        shared: null,
        secrets: null,
      },
      machines: {
        "m-server": {
          id: "m-server",
          name: "Server",
          online: true,
          reach: "up",
          why: null,
          copy: false,
          closed: false,
          reading: "machine",
          stopped: null,
          version: "0.4.0",
          capabilities: ["computer_use"],
          accounts: [],
          catalog: [],
          profiles: [],
          defaults: null,
          elsewhere: null,
          ready: true,
          connection: 1,
          draft: {
            project: null,
            target: null,
            profile: null,
            account: null,
            permission: "ask",
            isolation: "auto",
          },
          recent: [],
        },
      },
      computerAlert: {
        active: true,
        thread: "s2",
        app: "Text Editor",
        message: "Reviewing server logs",
        machine: "m-server",
      },
    });
    const lookOnlyHtml = renderToStaticMarkup(createElement(ComputerBanner));
    expect(lookOnlyHtml).toContain("Computer Use active in Text Editor");
    expect(lookOnlyHtml).toContain("Open");
    expect(lookOnlyHtml).not.toContain("Pause");
    expect(lookOnlyHtml).not.toContain("Emergency stop");
    expect(harness.unstableSelectors).toEqual([]);
  });

  it("ComputerSettings renders simplified direct-screen settings, exclusions, and readiness (including Stay awake) with zero unstable selectors", () => {
    setMockState({
      capabilities: ["computer_use"],
      settings: SAMPLE_SETTINGS,
      computerStatuses: { "": SAMPLE_STATUS },
    });
    const html = renderToStaticMarkup(createElement(ComputerSettings));
    expect(html).toContain("Allow AI threads to use this computer");
    expect(html).not.toContain("Default isolation mode");
    expect(html).toContain("Allow remote control through Octet Connect");
    expect(html).toContain("Extra excluded apps");
    expect(html).toContain(PERMANENT_EXCLUSIONS_SUMMARY);
    expect(html).toContain("Platform readiness and permissions");
    expect(html).toContain("Stay awake (PC &amp; display)");
    expect(html).toContain("On — keeps screen awake during Computer Use");
    expect(html).toContain("Change in General");
    expect(html).not.toContain("Start sandbox");
    expect(harness.unstableSelectors).toEqual([]);

    // Also verify Stay awake off copy renders cleanly.
    setMockState({
      capabilities: ["computer_use"],
      settings: { ...SAMPLE_SETTINGS, keep_awake: false },
      computerStatuses: { "": SAMPLE_STATUS },
    });
    const offHtml = renderToStaticMarkup(createElement(ComputerSettings));
    expect(offHtml).toContain("Off — PC or screen may sleep");
    expect(harness.unstableSelectors).toEqual([]);
  });

  it("ComputerPane renders disabled, active AI, and user takeover states with zero unstable selectors", () => {
    // 1. Disabled state
    setMockState({
      capabilities: ["computer_use"],
      computerStatuses: { "": { ...SAMPLE_STATUS, enabled: false } },
      computers: {
        "t-cu": {
          state: makeComputerState({ enabled: false, holder: "idle", approved_apps: [] }),
          windows: [],
          heard: 1,
          problem: null,
        },
      },
    });
    const disabledHtml = renderToStaticMarkup(
      createElement(ComputerPane, { thread: SAMPLE_THREAD, onClose: () => undefined }),
    );
    expect(disabledHtml).toContain("Computer Use is turned off");
    expect(disabledHtml).toContain("Open Computer Use settings");
    expect(harness.unstableSelectors).toEqual([]);

    // 2. Active AI state
    setMockState({
      capabilities: ["computer_use"],
      computerStatuses: { "": SAMPLE_STATUS },
      computers: {
        "t-cu": {
          state: makeComputerState({
            enabled: true,
            holder: "ai",
            active_window: SAMPLE_WINDOW,
            approved_apps: ["Notepad", "Calculator"],
          }),
          windows: [SAMPLE_WINDOW],
          heard: 1,
          problem: null,
        },
      },
    });
    const aiHtml = renderToStaticMarkup(
      createElement(ComputerPane, { thread: SAMPLE_THREAD, onClose: () => undefined }),
    );
    expect(aiHtml).toContain("AI controlling Notepad");
    expect(aiHtml).toContain("Take over");
    expect(aiHtml).toContain("Pause");
    expect(aiHtml).toContain("Emergency stop");
    expect(aiHtml).toContain("Notepad");
    expect(aiHtml).toContain("Calculator");
    expect(aiHtml).toContain("Revoke all");
    expect(harness.unstableSelectors).toEqual([]);

    // 3. User takeover state
    setMockState({
      capabilities: ["computer_use"],
      computerStatuses: { "": SAMPLE_STATUS },
      computers: {
        "t-cu": {
          state: makeComputerState({
            enabled: true,
            holder: "user",
            active_window: SAMPLE_WINDOW,
            approved_apps: ["Notepad"],
          }),
          windows: [SAMPLE_WINDOW],
          heard: 1,
          problem: null,
        },
      },
    });
    const userHtml = renderToStaticMarkup(
      createElement(ComputerPane, { thread: SAMPLE_THREAD, onClose: () => undefined }),
    );
    expect(userHtml).toContain("You have control");
    expect(userHtml).toContain("Hand back");
    expect(userHtml).toContain("clicks and keys go directly to Notepad");
    expect(harness.unstableSelectors).toEqual([]);
  });
});
