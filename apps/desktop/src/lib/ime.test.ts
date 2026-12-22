import { describe, expect, it } from "vitest";
import { IME_COMPOSITION_END_GRACE_MS, isImeEvent } from "./ime";

describe("isImeEvent", () => {
  it("returns true when event.isComposing is true", () => {
    expect(isImeEvent({ isComposing: true })).toBe(true);
  });

  it("returns true when event.nativeEvent.isComposing is true", () => {
    expect(isImeEvent({ nativeEvent: { isComposing: true } })).toBe(true);
  });

  it("returns true when keyCode or nativeEvent.keyCode is 229", () => {
    expect(isImeEvent({ keyCode: 229 })).toBe(true);
    expect(isImeEvent({ nativeEvent: { keyCode: 229 } })).toBe(true);
  });

  it("returns true for keydown within 50ms after compositionend (WebKit race)", () => {
    expect(IME_COMPOSITION_END_GRACE_MS).toBe(50);
    expect(isImeEvent({ isComposing: false, keyCode: 13 }, 1000, 1000)).toBe(true);
    expect(isImeEvent({ isComposing: false, keyCode: 13 }, 1000, 1050)).toBe(true);
    expect(isImeEvent({ isComposing: false, keyCode: 13 }, 1000, 1051)).toBe(false);
  });

  it("returns false for normal Enter or Escape key events", () => {
    expect(isImeEvent({ isComposing: false, keyCode: 13 })).toBe(false);
    expect(isImeEvent({ isComposing: false, keyCode: 27 })).toBe(false);
    expect(isImeEvent({ nativeEvent: { isComposing: false, keyCode: 13 } })).toBe(false);
    expect(isImeEvent({})).toBe(false);
  });
});
