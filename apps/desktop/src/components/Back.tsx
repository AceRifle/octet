// Back, wherever it comes from: the arrow in a top bar, the phone's own Back
// button, Escape in a browser. The rules are in `lib/back.ts`; this is where
// the page hears the presses and does the step.

import { backStep } from "../lib/back";
import { isNarrow } from "../lib/narrow";
import { getState, onScreen, takeStep } from "../lib/store";
import { IconButton } from "./ui";

/** A dialog or a menu is open: Back closes it (each closes itself on Escape). */
export function overlayOpen(): boolean {
  return typeof document !== "undefined" && document.querySelector(".dialog-backdrop, .popover") !== null;
}

/** One step up from what is on screen (no dialog or menu is open). */
export function stepBack(): void {
  takeStep(backStep(onScreen(getState(), isNarrow()), overlayOpen()));
}

/**
 * The phone's Back button: it does what Escape does where the keyboard is
 * (an open dialog, menu or list closes itself, a field lets go of what was
 * being typed), and otherwise one step up (`App` hears the Escape). In a
 * terminal it is not handed to the shell. A field that does nothing with it
 * lets go, and Back goes on: Android has closed the keyboard already, and the
 * field must not hold every later Back.
 */
export function pressBack(): void {
  const at = document.activeElement;
  const target =
    at instanceof HTMLElement && at !== document.body && at.closest(".terminal-screen, .browser-picture-keys") === null ? at : document.body;
  const escape = new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true });
  target.dispatchEvent(escape);
  if (!escape.defaultPrevented && target instanceof HTMLInputElement) {
    target.blur();
    if (!overlayOpen()) stepBack();
  }
}

/**
 * Whether an Escape that reached the window should go one step up: nothing
 * took it on its way (a dialog, a menu, the `/` list, a field of its own),
 * and no dialog or menu is open.
 */
export function escapeGoesBack(event: KeyboardEvent): boolean {
  if (event.key !== "Escape" || event.defaultPrevented) return false;
  // A text field's own Escape (the search, a name being changed, the message box) is that field's.
  if (event.target instanceof HTMLInputElement || event.target instanceof HTMLTextAreaElement) return false;
  if (event.target instanceof HTMLElement && event.target.isContentEditable) return false;
  return !overlayOpen();
}

/** The arrow at the start of a top bar in the phone layout. */
export function BackButton({ label = "Back" }: { label?: string }) {
  return <IconButton icon="left" size={20} label={label} className="back-button" onClick={stepBack} />;
}
