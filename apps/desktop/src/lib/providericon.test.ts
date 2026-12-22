import { describe, expect, it } from "vitest";

import { initials, providerMark } from "./providericon";

describe("providerMark", () => {
  it("gives each program with a mark its own", () => {
    expect(providerMark("claude")).toEqual({ mark: "claude" });
    expect(providerMark("codex")).toEqual({ mark: "openai" });
    expect(providerMark("antigravity")).toEqual({ mark: "antigravity" });
    expect(providerMark("cursor")).toEqual({ mark: "cursor" });
    expect(providerMark("opencode")).toEqual({ mark: "opencode" });
    expect(providerMark("copilot")).toEqual({ mark: "github" });
    expect(providerMark("grok")).toEqual({ mark: "grok" });
  });

  it("names the API-key providers with or without their -api", () => {
    expect(providerMark("anthropic-api")).toEqual({ mark: "anthropic" });
    expect(providerMark("anthropic")).toEqual({ mark: "anthropic" });
    expect(providerMark("openai-api")).toEqual({ mark: "openai" });
    expect(providerMark("xai-api")).toEqual({ mark: "grok" });
    expect(providerMark("openrouter")).toEqual({ mark: "openrouter" });
  });

  it("does not care about case or spaces around the id", () => {
    expect(providerMark(" Claude ")).toEqual({ mark: "claude" });
  });

  it("falls back to two letters, from the name when there is one", () => {
    expect(providerMark("kimi")).toEqual({ letters: "KI" });
    expect(providerMark("kiro", "Kiro")).toEqual({ letters: "KI" });
    expect(providerMark("gemini-api", "Gemini API")).toEqual({ letters: "GA" });
    expect(providerMark("moonshot-api")).toEqual({ letters: "MA" });
    expect(providerMark("someday", "  ")).toEqual({ letters: "SO" });
    expect(providerMark("", "")).toEqual({ letters: "" });
  });
});

describe("initials", () => {
  it("takes the first letters of two words, or two of one", () => {
    expect(initials("Moonshot (Kimi) API")).toBe("MK");
    expect(initials("Kimi")).toBe("KI");
    expect(initials("ClaudeProx")).toBe("CP");
    expect(initials("Theo's Codex")).toBe("TC");
    expect(initials("")).toBe("");
  });
});
