// The window's own buttons (minimize, maximize or restore, close): drawn only
// in the computer's program on Windows, whose window has no title bar of
// Windows' own; never on the phone or in a browser. What each says and draws,
// and which of the program's calls a click makes, without a screen.

import { afterEach, describe, expect, it, vi } from "vitest";

import type { WindowFrame } from "./bridge";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
});

/** The buttons as drawn into text: each one's label and glyph, in order. */
async function drawn(): Promise<{ html: string; buttons: { label: string; glyph: string }[] }> {
  const React = await import("react");
  const { renderToString } = await import("react-dom/server");
  const { WindowButtons } = await import("../components/WindowButtons");
  const html = renderToString(React.createElement(WindowButtons));
  const buttons = [...html.matchAll(/aria-label="([^"]*)"[^>]*>\s*<svg[^>]*data-glyph="([^"]*)"/g)].map((match) => ({
    label: match[1]!,
    glyph: match[2]!,
  }));
  return { html, buttons };
}

/** A window that notes what it is asked, and is maximized when told. */
function fakeWindow(): { frame: WindowFrame; asked: string[]; maximize(to: boolean): void } {
  const asked: string[] = [];
  let maximized = false;
  let tell: ((maximized: boolean) => void) | null = null;
  return {
    asked,
    maximize: (to) => {
      maximized = to;
      tell?.(to);
    },
    frame: {
      minimize: async () => void asked.push("minimize"),
      toggleMaximize: async () => void asked.push("toggleMaximize"),
      close: async () => void asked.push("close"),
      isMaximized: async () => maximized,
      onMaximized: async (listener) => {
        tell = listener;
        listener(maximized);
        return () => {
          tell = null;
        };
      },
    },
  };
}

describe("the buttons' words and glyphs", () => {
  it("are minimize, maximize and close in Windows' order, with restore while maximized", async () => {
    const { captionButtons } = await import("./windowframe");
    expect(captionButtons(false)).toEqual([
      { button: "minimize", label: "Minimize", glyph: "minimize" },
      { button: "maximize", label: "Maximize", glyph: "maximize" },
      { button: "close", label: "Close", glyph: "close" },
    ]);
    expect(captionButtons(true).map((shown) => [shown.button, shown.label, shown.glyph])).toEqual([
      ["minimize", "Minimize", "minimize"],
      ["maximize", "Restore", "restore"],
      ["close", "Close", "close"],
    ]);
  });
});

describe("drawn where the program says so", () => {
  it("nothing before the program has answered, and nothing when it gives no frame", async () => {
    const frame = await import("./windowframe");
    expect((await drawn()).html).toBe("");
    await frame.loadWindowFrame(async () => null);
    expect(frame.frameState()).toEqual({ own: false, maximized: false });
    expect((await drawn()).html).toBe("");
    expect(frame.dragRegion(frame.frameState().own)).toEqual({});
  });

  it("three buttons whose label and glyph follow the window's maximized state", async () => {
    const frame = await import("./windowframe");
    const window = fakeWindow();
    await frame.loadWindowFrame(async () => window.frame);
    expect(frame.frameState()).toEqual({ own: true, maximized: false });
    expect(frame.dragRegion(true)).toEqual({ "data-tauri-drag-region": "deep" });
    expect((await drawn()).buttons).toEqual([
      { label: "Minimize", glyph: "minimize" },
      { label: "Maximize", glyph: "maximize" },
      { label: "Close", glyph: "close" },
    ]);
    // Maximized by other means (Win+Up, a double click on a bar): the button says Restore.
    window.maximize(true);
    expect((await drawn()).buttons).toEqual([
      { label: "Minimize", glyph: "minimize" },
      { label: "Restore", glyph: "restore" },
      { label: "Close", glyph: "close" },
    ]);
    window.maximize(false);
    expect((await drawn()).buttons.map((button) => button.label)).toEqual(["Minimize", "Maximize", "Close"]);
    // (Ordinary buttons, reached by Tab: none is taken out of the order.)
    expect((await drawn()).html).not.toContain("tabindex");
  });

  it("a click calls the window's own function for that button", async () => {
    const frame = await import("./windowframe");
    const window = fakeWindow();
    await frame.press("close");
    expect(window.asked).toEqual([]);
    await frame.loadWindowFrame(async () => window.frame);
    await frame.press("minimize");
    await frame.press("maximize");
    await frame.press("close");
    expect(window.asked).toEqual(["minimize", "toggleMaximize", "close"]);
  });

  it("the program is asked once", async () => {
    const frame = await import("./windowframe");
    const ask = vi.fn(async () => fakeWindow().frame);
    await Promise.all([frame.loadWindowFrame(ask), frame.loadWindowFrame(ask)]);
    await frame.loadWindowFrame(ask);
    expect(ask).toHaveBeenCalledTimes(1);
  });
});

/**
 * The page in the computer's program: a stand-in for what Tauri puts into the
 * page (`__TAURI_INTERNALS__`), answering `window_buttons` with `buttons`
 * (or not knowing it at all), and the window's own calls.
 */
function inTheProgram(buttons: boolean | "unknown") {
  const asked: { cmd: string; args: Record<string, unknown> }[] = [];
  let maximized = false;
  const callbacks = new Map<number, (event: unknown) => void>();
  let resized: ((event: unknown) => void) | null = null;
  let next = 1;
  const internals = {
    metadata: { currentWindow: { label: "main" }, currentWebview: { windowLabel: "main", label: "main" } },
    transformCallback: (callback: (event: unknown) => void) => {
      const id = next++;
      callbacks.set(id, callback);
      return id;
    },
    unregisterCallback: (id: number) => callbacks.delete(id),
    invoke: async (cmd: string, args: Record<string, unknown> = {}) => {
      asked.push({ cmd, args });
      switch (cmd) {
        case "app_info":
          return { version: "1.5.0", home: null, providers: [] };
        case "window_buttons":
          if (buttons === "unknown") throw "Command window_buttons not found";
          return buttons;
        case "plugin:window|is_maximized":
          return maximized;
        case "plugin:event|listen":
          if (args.event === "tauri://resize") resized = callbacks.get(args.handler as number) ?? null;
          return next++;
        case "plugin:window|minimize":
        case "plugin:window|toggle_maximize":
        case "plugin:window|close":
          return null;
        default:
          throw `Command ${cmd} not found`;
      }
    },
  };
  vi.stubGlobal("window", { __TAURI_INTERNALS__: internals, __TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener: () => undefined } });
  return {
    asked,
    /** The window is maximized or restored by any means: it changes size, and Tauri says so. */
    resize(to: boolean) {
      maximized = to;
      resized?.({ event: "tauri://resize", id: 0, payload: { width: 1, height: 1 } });
    },
  };
}

describe("the computer's program", () => {
  it("on Windows gives a frame whose buttons call the window's own minimize, maximize and close", async () => {
    const program = inTheProgram(true);
    const { backend } = await import("./bridge");
    const frame = await import("./windowframe");
    await frame.loadWindowFrame(() => backend().then((api) => api.windowFrame()));
    expect(frame.frameState()).toEqual({ own: true, maximized: false });

    await frame.press("minimize");
    await frame.press("maximize");
    await frame.press("close");
    const windowCalls = program.asked.filter((call) =>
      ["plugin:window|minimize", "plugin:window|toggle_maximize", "plugin:window|close"].includes(call.cmd),
    );
    expect(windowCalls).toEqual([
      { cmd: "plugin:window|minimize", args: { label: "main" } },
      { cmd: "plugin:window|toggle_maximize", args: { label: "main" } },
      { cmd: "plugin:window|close", args: { label: "main" } },
    ]);

    // Maximized by whatever means: the state follows, and so do the label and glyph.
    program.resize(true);
    await vi.waitFor(() => expect(frame.frameState().maximized).toBe(true));
    expect((await drawn()).buttons.map((button) => button.label)).toEqual(["Minimize", "Restore", "Close"]);
    program.resize(false);
    await vi.waitFor(() => expect(frame.frameState().maximized).toBe(false));
  });

  it("where the system keeps its own title bar, or in a program from before, gives none", async () => {
    for (const answer of [false, "unknown"] as const) {
      vi.resetModules();
      const program = inTheProgram(answer);
      const { backend } = await import("./bridge");
      const frame = await import("./windowframe");
      await frame.loadWindowFrame(() => backend().then((api) => api.windowFrame()));
      expect(frame.frameState().own).toBe(false);
      expect((await drawn()).html).toBe("");
      expect(program.asked.some((call) => call.cmd.startsWith("plugin:window|"))).toBe(false);
    }
  });
});

describe("the app's top bars at the computer", () => {
  /** The computer's page against the stand-in engine, drawn as a whole. */
  async function openComputer() {
    vi.stubGlobal("location", { search: "" });
    vi.stubGlobal("window", {});
    vi.stubGlobal("document", { hidden: true, querySelector: () => null });
    vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => undefined, removeItem: () => undefined });
    vi.stubGlobal("self", globalThis);
    await import("./mock");
    const store = await import("./store");
    const frame = await import("./windowframe");
    await store.start();
    await vi.waitFor(() => expect(store.getState().phase === "ready" && "t5" in store.getState().threads).toBe(true), {
      timeout: 5000,
    });
    const draw = async () => {
      const React = await import("react");
      const { renderToString } = await import("react-dom/server");
      return renderToString(React.createElement((await import("../App")).App));
    };
    return { store, frame, draw };
  }

  /** The start tags carrying the drag attribute. */
  const dragging = (html: string) => [...html.matchAll(/<[a-z]+ class="([^"]*)"[^>]*data-tauri-drag-region="deep"/g)].map((match) => match[1]);

  it("with the window's own buttons: each bar drags the window, the buttons come last", async () => {
    const { store, frame, draw } = await openComputer();
    await frame.loadWindowFrame(async () => fakeWindow().frame);

    // A new thread: the list's top bar, and the empty bar over the page.
    store.selectThread(null);
    let html = await draw();
    expect(html).toMatch(/<div class="app app-own-frame"/);
    expect(dragging(html)).toEqual(["brand", "new-thread-strip"]);
    // The buttons are the last thing in the app: Tab reaches them after everything else.
    expect(html.slice(html.indexOf('class="window-buttons"'))).toMatch(/^class="window-buttons">(<button[^>]*>.*?<\/button>){3}<\/div><\/div>$/);

    // A thread: its header too.
    store.selectThread("t5");
    html = await draw();
    expect(dragging(html)).toEqual(["brand", "thread-head"]);

    // Settings with the whole window: its column's top bar, and the strip over the section
    // (the list stays drawn behind it, hidden, as it was).
    store.openSettings("general");
    html = await draw();
    expect(html).toMatch(/<nav class="sidebar sidebar-hidden"/);
    expect(dragging(html)).toEqual(["brand", "brand settings-nav-head", "settings-strip"]);
    store.closeSettings();

    store.openAutomations();
    html = await draw();
    expect(dragging(html)).toEqual(["brand", "settings-head"]);
    store.closeAutomations();
  });

  it("without them, nothing drags and nothing is kept free", async () => {
    const { store, frame, draw } = await openComputer();
    await frame.loadWindowFrame(async () => null);
    for (const go of [() => store.selectThread(null), () => store.selectThread("t5"), () => store.openSettings("general")]) {
      go();
      const html = await draw();
      expect(html).toMatch(/<div class="app"/);
      expect(html).not.toContain("data-tauri-drag-region");
      expect(html).not.toContain("window-buttons");
      expect(html).not.toContain("settings-strip");
      expect(html).not.toContain("new-thread-strip");
    }
  });
});

describe("the phone and the browser", () => {
  it("the development page in a browser draws none", async () => {
    vi.stubGlobal("location", { search: "" });
    vi.stubGlobal("window", {});
    const { backend } = await import("./bridge");
    expect(await (await backend()).windowFrame()).toBeNull();
  });

  it("the phone draws none, and never asks its program", async () => {
    const { openPhone } = await import("./phone.fixture");
    const page = await openPhone();
    expect(await page.api.windowFrame()).toBeNull();
    expect(page.used.has("windowFrame")).toBe(false);
    const frame = await import("./windowframe");
    await frame.loadWindowFrame(() => page.api.windowFrame());
    expect(frame.frameState().own).toBe(false);
    vi.stubGlobal("self", globalThis);
    const React = await import("react");
    const { renderToString } = await import("react-dom/server");
    const html = renderToString(React.createElement((await import("../App")).App));
    expect(html).toMatch(/<div class="app app-phone/);
    expect(html).not.toContain("window-buttons");
    expect(html).not.toContain("data-tauri-drag-region");
  });
});
