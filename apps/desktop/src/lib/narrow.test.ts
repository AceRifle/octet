// The phone layout's own rules that need no screen.

import { describe, expect, it } from "vitest";

import { focusesOnOpen } from "./narrow";

describe("the message box as a thread comes on screen", () => {
  it("waits to be tapped in the phone layout for a thread that is there, and is ready for a new one", () => {
    expect(focusesOnOpen(false, true)).toBe(false);
    expect(focusesOnOpen(true, true)).toBe(true);
  });

  it("takes the focus in the wide layout, as before", () => {
    expect(focusesOnOpen(false, false)).toBe(true);
    expect(focusesOnOpen(true, false)).toBe(true);
  });
});
