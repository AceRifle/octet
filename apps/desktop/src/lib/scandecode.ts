// Pure pixel QR decoder kept in its own module so desktop startup never
// parses `jsqr`; only the phone camera scanner loads it on demand.

import jsQR from "jsqr";

/** The text of a QR code in a picture (RGBA, row by row), or `null` when none is read. */
export function decodePixels(data: Uint8ClampedArray, width: number, height: number): string | null {
  const code = jsQR(data, width, height, { inversionAttempts: "attemptBoth" });
  return code === null || code.data === "" ? null : code.data;
}
