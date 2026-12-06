// The rules of a Model Profile's rows in the profile editor (Settings →
// Model Profiles): which model "Add a model" adds, which rows repeat one
// another, and the effort a row shows. No screen in here, so it is tested on
// its own (profilerows.test.ts); components/SettingsView.tsx draws the editor.

import type { ModelInfo, ProviderCatalog, Target } from "./types";

/** Said beside each of two rows that are the same model with the same settings. */
export const REPEATED = "Already in the list";
/** Why such a profile is not saved. */
export const REPEATS_REFUSED = "The same model with the same settings is in the list more than once.";
/** Why "Add a model" adds nothing: its tooltip. */
export const ALL_LISTED = "Every model is in the list already.";
/** The effort select's first choice for a model without an effort of its own: nothing is stored. */
export const DEFAULT_EFFORT = "Default";

/** The model a row names, when the catalog knows it. */
export function modelOf(catalog: readonly ProviderCatalog[], row: Pick<Target, "provider" | "model">): ModelInfo | undefined {
  return catalog.find((entry) => entry.provider === row.provider)?.models.find((entry) => entry.id === row.model);
}

/**
 * The default effort for a model: `"medium"` whenever the model offers it,
 * else its vendor-declared `default_effort` if offered, else the middle
 * offered level. `null` only when the model offers no effort levels.
 */
export function defaultEffortFor(model: Pick<ModelInfo, "efforts" | "default_effort"> | null | undefined): string | null {
  if (!model || model.efforts.length === 0) return null;
  if (model.efforts.includes("medium")) return "medium";
  if (model.default_effort !== null && model.efforts.includes(model.default_effort)) return model.default_effort;
  return model.efforts[Math.floor(model.efforts.length / 2)] ?? model.efforts[0] ?? null;
}

/** A model as a new row: its resolved default effort (none when it has none), no options. */
function rowFor(provider: string, model: ModelInfo): Target {
  return { provider, model: model.id, effort: defaultEffortFor(model), options: {} };
}

/**
 * The row "Add a model" adds: the default model of the first provider that
 * has no row yet, else the first model of any provider that is not listed;
 * `null` when every model is (never a copy of a row).
 */
export function nextRow(catalog: readonly ProviderCatalog[], rows: readonly Target[]): Target | null {
  const listed = (provider: string, model: string) => rows.some((row) => row.provider === provider && row.model === model);
  for (const provider of catalog) {
    if (rows.some((row) => row.provider === provider.provider)) continue;
    const model = provider.models.find((entry) => entry.is_default) ?? provider.models[0];
    if (model !== undefined) return rowFor(provider.provider, model);
  }
  for (const provider of catalog) {
    const model = provider.models.find((entry) => !listed(provider.provider, entry.id));
    if (model !== undefined) return rowFor(provider.provider, model);
  }
  return null;
}

/** The effort in force for a row: its own, else its model's resolved default; `null`: none. */
export function effortInForce(catalog: readonly ProviderCatalog[], row: Target): string | null {
  return row.effort ?? defaultEffortFor(modelOf(catalog, row));
}

/** The row with the effort in force written in (as the card in Settings and the picker say it). */
export function withEffortInForce(catalog: readonly ProviderCatalog[], row: Target): Target {
  return { ...row, effort: effortInForce(catalog, row) };
}

/** What a row's effort select shows: the effort in force; `""` stands for "Default" (nothing stored, no efforts). */
export function shownEffort(model: ModelInfo, row: Target): string {
  return row.effort ?? defaultEffortFor(model) ?? "";
}

/** The choices of a row's effort select, as `[value, words]`: "Default" first only for a model with no efforts. */
export function effortChoices(model: ModelInfo, row: Target): [string, string][] {
  const choices: [string, string][] = model.efforts.map((effort) => [effort, effort]);
  // (What is stored is shown as it is, also an effort the model no longer lists.)
  if (row.effort != null && row.effort !== "" && !model.efforts.includes(row.effort)) choices.push([row.effort, row.effort]);
  return model.efforts.length === 0 ? [["", DEFAULT_EFFORT], ...choices] : choices;
}

/** The options that are on, in one order, so that two rows can be told the same. */
function optionsKey(row: Target): string {
  return JSON.stringify(
    Object.entries(row.options ?? {})
      .filter(([, value]) => value !== undefined && value !== null && value !== false)
      .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)),
  );
}

/** What makes two rows the same: provider, model, effort in force and options. */
function sameness(catalog: readonly ProviderCatalog[], row: Target): string {
  return JSON.stringify([row.provider, row.model, effortInForce(catalog, row), optionsKey(row)]);
}

/** The rows (by their place) that are the same as another row of the list. */
export function repeatedRows(catalog: readonly ProviderCatalog[], rows: readonly Target[]): Set<number> {
  const seen = new Map<string, number[]>();
  rows.forEach((row, index) => {
    const key = sameness(catalog, row);
    seen.set(key, [...(seen.get(key) ?? []), index]);
  });
  return new Set([...seen.values()].filter((places) => places.length > 1).flat());
}
