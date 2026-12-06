// How a folder's path is shown: `~` only for this computer's own; how a
// thread's model is shown.

import { describe, expect, it } from "vitest";

import { asListed, modelName, pathShown, shortPath, targetLabel } from "./format";

const HOME = "C:\\Users\\sam";

describe("a path as it is shown", () => {
  it("shortens this computer's home folder to ~", () => {
    expect(shortPath("C:\\Users\\sam\\Projects\\shop", HOME)).toBe("~\\Projects\\shop");
    expect(shortPath("c:\\users\\SAM", HOME)).toBe("~");
    // Another folder that only starts with the same letters is not the home folder.
    expect(shortPath("C:\\Users\\samuel\\x", HOME)).toBe("C:\\Users\\samuel\\x");
    expect(shortPath("/home/sam/x", null)).toBe("/home/sam/x");
    expect(pathShown("C:\\Users\\sam\\Projects\\shop", HOME, true)).toBe("~\\Projects\\shop");
  });

  it("shows a path of another computer whole, also when it starts with this computer's home folder", () => {
    const there = "C:\\Users\\sam\\AppData\\Local\\Temp\\octet-server\\project";
    expect(pathShown(there, HOME, false)).toBe(there);
    expect(pathShown("/home/sam/projects/api", "/home/sam", false)).toBe("/home/sam/projects/api");
    expect(pathShown("/srv/work", HOME, false)).toBe("/srv/work");
  });
});

describe("a thread kept on one of a family's variants", () => {
  const catalog = [
    {
      provider: "antigravity",
      name: "Antigravity",
      models: [
        { id: "gemini-4-carbon", name: "Gemini 4 Carbon", description: "", efforts: ["low", "medium", "high"], default_effort: null, options: [], is_default: false },
      ],
    },
  ];

  it("is shown as the family, with that level as its effort unless it has one of its own", () => {
    const kept = { provider: "antigravity", model: "gemini-4-carbon-medium" };
    expect(asListed(catalog, kept)).toEqual({ provider: "antigravity", model: "gemini-4-carbon", effort: "medium" });
    expect(asListed(catalog, { ...kept, effort: "low" })).toEqual({ provider: "antigravity", model: "gemini-4-carbon", effort: "low" });
    expect(modelName(catalog, kept)).toBe("Gemini 4 Carbon");
    expect(targetLabel(catalog, kept)).toBe("Gemini 4 Carbon · medium");
  });

  it("leaves anything else as it is", () => {
    for (const model of ["gemini-4-carbon", "gemini-4-carbon-xhigh", "gemini-4-carbon-fast", "gemini-9-high", "high"]) {
      const target = { provider: "antigravity", model };
      expect(asListed(catalog, target)).toBe(target);
    }
  });
});

describe("legacy Claude aliases and [1m] variants", () => {
  const catalog = [
    {
      provider: "claude",
      name: "Claude Code",
      models: [
        { id: "claude-opus-5-5", name: "Opus 5.5", description: "", efforts: ["low", "medium", "high"], default_effort: "medium", options: [], is_default: true },
        { id: "claude-fable-5-2[1m]", name: "Fable 5.2 (1M)", description: "", efforts: ["low", "medium", "high"], default_effort: "medium", options: [], is_default: false },
        { id: "claude-mythos-5-2", name: "Mythos 5.2", description: "", efforts: ["low", "medium", "high"], default_effort: "medium", options: [], is_default: false },
        { id: "claude-mythos-5-1", name: "Mythos 5.1", description: "", efforts: ["low", "medium", "high"], default_effort: "medium", options: [], is_default: false },
        { id: "claude-sonnet-5-5", name: "Sonnet 5.5", description: "", efforts: ["low", "medium", "high"], default_effort: "medium", options: [], is_default: false },
        { id: "claude-haiku-5-5", name: "Haiku 5.5", description: "", efforts: [], default_effort: null, options: [], is_default: false },
      ],
    },
  ];

  it("resolves bare Claude family aliases, default, and [1m] base IDs while preserving effort", () => {
    expect(asListed(catalog, { provider: "claude", model: "opus", effort: "high" })).toEqual({
      provider: "claude",
      model: "claude-opus-5-5",
      effort: "high",
    });
    expect(asListed(catalog, { provider: "claude", model: "fable", effort: "low" })).toEqual({
      provider: "claude",
      model: "claude-fable-5-2[1m]",
      effort: "low",
    });
    expect(asListed(catalog, { provider: "claude", model: "default", effort: "medium" })).toEqual({
      provider: "claude",
      model: "claude-opus-5-5",
      effort: "medium",
    });
    expect(asListed(catalog, { provider: "claude", model: "claude-fable-5-2", effort: "high" })).toEqual({
      provider: "claude",
      model: "claude-fable-5-2[1m]",
      effort: "high",
    });
    expect(asListed(catalog, { provider: "claude", model: "mythos", effort: "medium" })).toEqual({
      provider: "claude",
      model: "claude-mythos-5-2",
      effort: "medium",
    });
    expect(modelName(catalog, { provider: "claude", model: "fable" })).toBe("Fable 5.2 (1M)");
  });

  it("also matches [1m] target to base catalog ID", () => {
    expect(asListed(catalog, { provider: "claude", model: "claude-opus-5-5[1m]", effort: "low" })).toEqual({
      provider: "claude",
      model: "claude-opus-5-5",
      effort: "low",
    });
  });
});
