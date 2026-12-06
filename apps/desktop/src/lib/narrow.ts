// The phone layout: one thing on screen at a time, worked with a thumb. It
// applies by width (below `NARROW_WIDTH`), so that it can be seen and tried
// in a narrow browser window; the Windows app's window is never that narrow.
// What depends on *being* a phone (the Back button, the camera, leaving the
// app) is `onPhone()` in `phone.ts`, not this.
//
// Also kept here: the height of what can be seen. On Android the keyboard
// covers the page (`innerHeight` stays, `visualViewport` shrinks), so the
// app's height follows `visualViewport` through two CSS variables on the
// page's root: `--seen-height` and `--seen-top`.

import { useSyncExternalStore } from "react";

import { onPhone } from "./phone";

/** Below this width (in CSS pixels) the page is in the phone layout. */
export const NARROW_WIDTH = 720;

const QUERY = `(max-width: ${NARROW_WIDTH - 0.02}px)`;

function media(): MediaQueryList | null {
  try {
    return typeof window !== "undefined" && typeof window.matchMedia === "function" ? window.matchMedia(QUERY) : null;
  } catch {
    return null;
  }
}

/** Whether the page is in the phone layout right now. */
export function isNarrow(): boolean {
  return media()?.matches ?? false;
}

function subscribe(listener: () => void): () => void {
  const list = media();
  if (list === null) return () => undefined;
  list.addEventListener("change", listener);
  return () => list.removeEventListener("change", listener);
}

/** `isNarrow`, drawn again when it changes. (Never narrow where there is no window, as in the tests.) */
export function useNarrow(): boolean {
  return useSyncExternalStore(subscribe, isNarrow, () => false);
}

/**
 * Whether the message box takes the focus as a thread comes on screen. In
 * the phone layout only for a new thread: an existing one is read first (on
 * a phone the keyboard would cover half of it); the keyboard comes when the
 * box is tapped. The wide layout always.
 */
export function focusesOnOpen(newThread: boolean, narrow: boolean): boolean {
  return newThread || !narrow;
}

/** Whether keyboard shortcuts are named ("Ctrl N"): not on a phone, nor in the phone layout. */
export function useKeyHints(): boolean {
  return !useNarrow() && !onPhone();
}

/**
 * Keep `--seen-height` and `--seen-top` on the page's root at the part of
 * the page that can be seen (the keyboard covers the rest). Returns a way to
 * stop. Where there is no `visualViewport` nothing is set, and the app is as
 * high as the window.
 */
export function followViewport(): () => void {
  const view = typeof window !== "undefined" ? window.visualViewport : null;
  if (view == null) return () => undefined;
  const root = document.documentElement;
  const update = () => {
    root.style.setProperty("--seen-height", `${Math.round(view.height)}px`);
    root.style.setProperty("--seen-top", `${Math.max(0, Math.round(view.offsetTop))}px`);
  };
  update();
  view.addEventListener("resize", update);
  view.addEventListener("scroll", update);
  return () => {
    view.removeEventListener("resize", update);
    view.removeEventListener("scroll", update);
    root.style.removeProperty("--seen-height");
    root.style.removeProperty("--seen-top");
  };
}
