import { describe, expect, it } from "vitest";

import { profileRowLabel, profileSummary } from "./format";
import {
  ALL_LISTED,
  DEFAULT_EFFORT,
  effortChoices,
  effortInForce,
  nextRow,
  REPEATED,
  repeatedRows,
  REPEATS_REFUSED,
  shownEffort,
} from "./profilerows";
import type { ModelInfo, ProviderCatalog, Target } from "./types";

function model(id: string, name: string, extra: Partial<ModelInfo> = {}): ModelInfo {
  return { id, name, description: "", efforts: [], default_effort: null, options: [], is_default: false, ...extra };
}

const OPUS = model("opus", "Opus 5.5", {
  efforts: ["low", "medium", "high"],
  default_effort: "high",
  options: [{ key: "fast", label: "Fast mode", description: "" }],
  is_default: true,
});
const SONNET = model("sonnet", "Sonnet 5.5", { efforts: ["low", "medium", "high"], default_effort: "medium" });
const SOL = model("gpt-6-sol", "GPT-6-Sol", { efforts: ["low", "medium", "high"], default_effort: "medium", is_default: true });
/** An API provider's model: efforts, but no default effort. */
const API_OPUS = model("claude-opus-5-5", "Claude Opus 5.5", { efforts: ["low", "medium", "high"] });
const API_HAIKU = model("claude-haiku-5", "Claude Haiku 5", { efforts: ["low", "medium", "high"] });

const CATALOG: ProviderCatalog[] = [
  { provider: "claude", name: "Claude", models: [OPUS, SONNET] },
  { provider: "codex", name: "Codex (OpenAI)", models: [SOL] },
  { provider: "anthropic", name: "Anthropic API", models: [API_OPUS, API_HAIKU] },
];

const row = (provider: string, modelId: string, effort: string | null = null, options: Record<string, unknown> = {}): Target => ({
  provider,
  model: modelId,
  effort,
  options,
});

describe("Add a model", () => {
  it("adds the default model of the first provider that has no row yet", () => {
    expect(nextRow(CATALOG, [])).toEqual(row("claude", "opus", "medium"));
    expect(nextRow(CATALOG, [row("claude", "opus", "medium")])).toEqual(row("codex", "gpt-6-sol", "medium"));
    // Even without a vendor default, a model with efforts defaults to "medium".
    expect(nextRow(CATALOG, [row("claude", "opus"), row("codex", "gpt-6-sol")])).toEqual(row("anthropic", "claude-opus-5-5", "medium"));
  });

  it("then the first model of any provider that is not listed, never a copy of a row", () => {
    const all = [row("claude", "opus"), row("codex", "gpt-6-sol"), row("anthropic", "claude-opus-5-5")];
    expect(nextRow(CATALOG, all)).toEqual(row("claude", "sonnet", "medium"));
    expect(nextRow(CATALOG, [...all, row("claude", "sonnet")])).toEqual(row("anthropic", "claude-haiku-5", "medium"));
  });

  it("adds nothing once every model is listed, and says why", () => {
    const every = [row("claude", "opus"), row("claude", "sonnet"), row("codex", "gpt-6-sol"), row("anthropic", "claude-opus-5-5"), row("anthropic", "claude-haiku-5")];
    expect(nextRow(CATALOG, every)).toBeNull();
    // (Another effort of a listed model does not make it a new one.)
    expect(nextRow(CATALOG, [...every.slice(0, 4), row("anthropic", "claude-haiku-5", "low")])).toBeNull();
    expect(nextRow([], [])).toBeNull();
    expect(ALL_LISTED).toBe("Every model is in the list already.");
  });
});

describe("rows that repeat", () => {
  it("marks both rows of the same model with the same effort in force and options", () => {
    // The user's profile: Opus twice, Sol three times.
    const rows = [
      row("claude", "opus", "high"),
      row("claude", "opus", "high"),
      row("codex", "gpt-6-sol", "medium"),
      row("codex", "gpt-6-sol", null),
      row("codex", "gpt-6-sol", "medium"),
      row("anthropic", "claude-opus-5-5"),
    ];
    expect([...repeatedRows(CATALOG, rows)].sort()).toEqual([0, 1, 2, 3, 4]);
    expect(REPEATED).toBe("Already in the list");
    expect(REPEATS_REFUSED).toBe("The same model with the same settings is in the list more than once.");
  });

  it("takes a row's own effort, else its model's resolved default, as its effort", () => {
    // Nothing stored resolves to "medium": the same as "medium" stored.
    expect(repeatedRows(CATALOG, [row("claude", "opus"), row("claude", "opus", "medium")]).size).toBe(2);
    expect(repeatedRows(CATALOG, [row("claude", "opus"), row("claude", "opus", "low")]).size).toBe(0);
    // A model without a vendor default still resolves to "medium".
    expect(repeatedRows(CATALOG, [row("anthropic", "claude-opus-5-5"), row("anthropic", "claude-opus-5-5", "low")]).size).toBe(0);
    expect(repeatedRows(CATALOG, [row("anthropic", "claude-opus-5-5"), row("anthropic", "claude-opus-5-5", "medium")]).size).toBe(2);
    expect(repeatedRows(CATALOG, [row("anthropic", "claude-opus-5-5"), row("anthropic", "claude-opus-5-5")]).size).toBe(2);
  });

  it("tells rows apart by their options, in any order, and by provider", () => {
    expect(repeatedRows(CATALOG, [row("claude", "opus", "high", { fast: true }), row("claude", "opus", "high")]).size).toBe(0);
    expect(repeatedRows(CATALOG, [row("claude", "opus", "high", { fast: true }), row("claude", "opus", "high", { fast: true })]).size).toBe(2);
    // An option switched off is no option.
    expect(repeatedRows(CATALOG, [row("claude", "opus", "high", { fast: false }), row("claude", "opus", "high")]).size).toBe(2);
    expect(repeatedRows(CATALOG, [row("claude", "opus", "high", { a: true, b: true }), row("claude", "opus", "high", { b: true, a: true })]).size).toBe(2);
    expect(repeatedRows(CATALOG, [row("claude", "opus", "high"), row("codex", "opus", "high")]).size).toBe(0);
  });
});

describe("the effort a row shows", () => {
  it("shows what is stored, else the model's resolved default", () => {
    expect(shownEffort(OPUS, row("claude", "opus", "low"))).toBe("low");
    expect(shownEffort(OPUS, row("claude", "opus"))).toBe("medium");
    expect(effortChoices(OPUS, row("claude", "opus"))).toEqual([
      ["low", "low"],
      ["medium", "medium"],
      ["high", "high"],
    ]);
  });

  it("omits blank Default whenever a model offers efforts, and resolves null to medium", () => {
    expect(shownEffort(API_OPUS, row("anthropic", "claude-opus-5-5"))).toBe("medium");
    expect(effortChoices(API_OPUS, row("anthropic", "claude-opus-5-5"))).toEqual([
      ["low", "low"],
      ["medium", "medium"],
      ["high", "high"],
    ]);
    expect(shownEffort(API_OPUS, row("anthropic", "claude-opus-5-5", "low"))).toBe("low");
    const noEfforts = model("plain", "Plain");
    expect(shownEffort(noEfforts, row("anthropic", "plain"))).toBe("");
    expect(effortChoices(noEfforts, row("anthropic", "plain"))).toEqual([["", DEFAULT_EFFORT]]);
    expect(DEFAULT_EFFORT).toBe("Default");
  });

  it("keeps a stored effort the model no longer lists as a choice", () => {
    expect(effortChoices(OPUS, row("claude", "opus", "max")).map(([value]) => value)).toEqual(["low", "medium", "high", "max"]);
    expect(shownEffort(OPUS, row("claude", "opus", "max"))).toBe("max");
  });

  it("is said the same way on the card and in the picker: the effort in force", () => {
    expect(effortInForce(CATALOG, row("claude", "opus"))).toBe("medium");
    expect(effortInForce(CATALOG, row("anthropic", "claude-opus-5-5"))).toBe("medium");
    expect(effortInForce(CATALOG, row("gone", "model"))).toBeNull();
    expect(profileRowLabel(CATALOG, row("claude", "opus"))).toBe("Opus 5.5 · medium");
    expect(profileRowLabel(CATALOG, row("anthropic", "claude-opus-5-5"))).toBe("Claude Opus 5.5 · medium");
    expect(profileRowLabel(CATALOG, row("anthropic", "claude-opus-5-5", "low"))).toBe("Claude Opus 5.5 · low");
    expect(profileSummary(CATALOG, { alias: "p", rows: [row("claude", "opus"), row("anthropic", "claude-opus-5-5")], accounts: null })).toBe(
      "Opus 5.5 · medium  →  Claude Opus 5.5 · medium",
    );
  });
});
