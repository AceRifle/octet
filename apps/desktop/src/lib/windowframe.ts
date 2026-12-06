// The window's own buttons and bar, where the page draws them: in the
// computer's program on Windows the window has no title bar of Windows' own
// (`src-tauri/src/main.rs`), as T3 Code's window on Windows has none (its
// title-bar overlay; MIT, see THIRD-PARTY-NOTICES.md). The three buttons
// stand over the top right of whatever is there (`WindowButtons`), every top
// bar keeps that width free (`--caption-inset` in `styles.css`) and drags the
// window (`dragRegion`). Everywhere else (the phone, the development page)
// there is nothing of this: `own` stays false.

import { useSyncExternalStore } from "react";

import type { WindowFrame } from "./bridge";

/** One of the three buttons. */
export type CaptionButton = "minimize" | "maximize" | "close";

/** What a button shows: its name for a screen reader and the pointer, and its glyph. */
export interface CaptionButtonShown {
  button: CaptionButton;
  label: string;
  glyph: "minimize" | "maximize" | "restore" | "close";
}

/**
 * The buttons, in Windows' order: minimize, maximize (restore when the
 * window is maximized), close.
 */
export function captionButtons(maximized: boolean): CaptionButtonShown[] {
  return [
    { button: "minimize", label: "Minimize", glyph: "minimize" },
    maximized
      ? { button: "maximize", label: "Restore", glyph: "restore" }
      : { button: "maximize", label: "Maximize", glyph: "maximize" },
    { button: "close", label: "Close", glyph: "close" },
  ];
}

/** What the page knows of the window: whether it draws the buttons, and whether the window is maximized. */
export interface FrameState {
  own: boolean;
  maximized: boolean;
}

const NONE: FrameState = { own: false, maximized: false };

let frame: WindowFrame | null = null;
let state: FrameState = NONE;
let loading: Promise<void> | null = null;
let stopListening: (() => void) | null = null;
const listeners = new Set<() => void>();

function set(next: FrameState): void {
  if (next.own === state.own && next.maximized === state.maximized) return;
  state = next;
  for (const listener of listeners) listener();
}

/**
 * Ask the program once whether the page draws the window's buttons, and
 * follow whether the window is maximized from then on. Never rejects: what
 * cannot be asked means no buttons.
 */
export function loadWindowFrame(ask: () => Promise<WindowFrame | null>): Promise<void> {
  loading ??= (async () => {
    const given = await ask().catch(() => null);
    if (given === null) return;
    frame = given;
    set({ own: true, maximized: false });
    stopListening = await given
      .onMaximized((maximized) => set({ own: true, maximized }))
      .catch(() => null);
  })();
  return loading;
}

/** What the page knows of the window now. */
export function frameState(): FrameState {
  return state;
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** `frameState`, drawn again when it changes. */
export function useWindowFrame(): FrameState {
  return useSyncExternalStore(subscribe, frameState, frameState);
}

/** A button was pressed. Close asks the window to close, as the system's own close button does. */
export async function press(button: CaptionButton): Promise<void> {
  if (frame === null) return;
  try {
    if (button === "minimize") await frame.minimize();
    else if (button === "maximize") await frame.toggleMaximize();
    else await frame.close();
  } catch {
    // (A window that cannot do it stays as it is; there is nothing to tell.)
  }
}

/**
 * The attribute that makes a top bar drag the window, and a double click on
 * it maximize or restore it (Tauri's own drag region, `deep`: anywhere in the
 * bar except on its buttons, fields, links and other controls). Nothing where
 * the page draws no buttons.
 */
export function dragRegion(own: boolean): { "data-tauri-drag-region"?: "deep" } {
  return own ? { "data-tauri-drag-region": "deep" } : {};
}

/** For the tests: forget the window, as a page opened anew. */
export function forgetWindowFrame(): void {
  stopListening?.();
  stopListening = null;
  frame = null;
  loading = null;
  state = NONE;
  for (const listener of listeners) listener();
}
