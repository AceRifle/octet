import { describe, expect, it } from "vitest";

import { contextRow, tokensShort } from "./contextrow";

describe("the context row", () => {
  it("writes tokens short, as T3 Code does", () => {
    expect([950, 9_500, 95_000, 1_200_000, null].map(tokensShort)).toEqual(["950", "9.5k", "95k", "1.2m", "0"]);
  });

  it("fills its bar as the memory is used, and says used / max", () => {
    expect(contextRow({ input_tokens: 0, output_tokens: 0, context_used: 50_000, context_window: 200_000 })).toEqual({
      label: "Context",
      fill: 25,
      tone: null,
      value: "50k / 200k",
      aria: "Context: 25% used",
      lines: ["Context: 25% used", "50,000 of 200,000 tokens", "Long chats are compacted when it fills up."],
    });
  });

  it("warns from 80% and alarms from 90%", () => {
    const at = (used: number) => contextRow({ input_tokens: 0, output_tokens: 0, context_used: used, context_window: 100 })?.tone;
    expect([at(79), at(80), at(90)]).toEqual([null, "warning", "error"]);
  });

  it("has no bar when the size is not said, and no row before anything is said", () => {
    expect(contextRow({ input_tokens: 0, output_tokens: 0, context_used: 1_500 })).toMatchObject({ fill: null, value: "1.5k" });
    expect(contextRow({ input_tokens: 10, output_tokens: 10 })).toBeNull();
    expect(contextRow(null)).toBeNull();
  });
});
