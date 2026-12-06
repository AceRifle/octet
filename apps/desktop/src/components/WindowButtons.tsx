// The window's minimize, maximize (restore) and close, drawn by the page at
// the window's top right where the window has no title bar of Windows' own:
// as Windows 11 draws them, and as T3 Code's window on Windows shows them
// (its title-bar overlay; MIT, see THIRD-PARTY-NOTICES.md). Each 46 px wide
// and as high as the top bar, thin 10 px glyphs; close turns red under the
// pointer. They come last in the page, so Tab reaches them after everything
// of the app. What they do and say is in `lib/windowframe.ts`.

import type { MouseEvent } from "react";

import { captionButtons, press, useWindowFrame, type CaptionButtonShown } from "../lib/windowframe";

function Glyph({ glyph }: { glyph: CaptionButtonShown["glyph"] }) {
  return (
    <svg
      width="10"
      height="10"
      viewBox="0 0 10 10"
      fill="none"
      stroke="currentColor"
      strokeWidth="1"
      aria-hidden="true"
      data-glyph={glyph}
    >
      {glyph === "minimize" && <path d="M0 5.5h10" />}
      {glyph === "maximize" && <rect x="0.5" y="0.5" width="9" height="9" rx="1" />}
      {glyph === "restore" && (
        <>
          <rect x="0.5" y="2.5" width="7" height="7" rx="1" />
          <path d="M2.5 2.5v-1a1 1 0 0 1 1-1h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1h-1" />
        </>
      )}
      {glyph === "close" && <path d="M0.5 0.5l9 9M9.5 0.5l-9 9" />}
    </svg>
  );
}

/** A click leaves the keyboard where it was (in the message box, say), as Windows' own buttons do. */
const keepFocus = (event: MouseEvent) => event.preventDefault();

export function WindowButtons() {
  const { own, maximized } = useWindowFrame();
  if (!own) return null;
  return (
    <div className="window-buttons">
      {captionButtons(maximized).map((shown) => (
        <button
          key={shown.button}
          type="button"
          className={`window-button window-button-${shown.button}`}
          aria-label={shown.label}
          title={shown.label}
          onMouseDown={keepFocus}
          onClick={() => void press(shown.button)}
        >
          <Glyph glyph={shown.glyph} />
        </button>
      ))}
    </div>
  );
}
