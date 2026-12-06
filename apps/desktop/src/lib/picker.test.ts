import { describe, expect, it } from "vitest";

import {
  API_KEY_WORDS,
  API_MARK,
  AUTOMATIC,
  AUTOMATIC_ABOUT,
  defaultEffortFor,
  effortColumn,
  kindOf,
  listHeader,
  PAID_PER_USE,
  SUBSCRIPTION,
  effortWord,
  emptyWords,
  entryKey,
  nextEntry,
  NO_EFFORTS,
  NO_MODELS,
  NO_PROFILES,
  pickerColumn,
  pickerMove,
  pickerNotices,
  pickerRows,
  PROFILE_MOVES,
  PROFILES_KEY,
  searchRows,
  selectedEntry,
  triggerWords,
  withModel,
  type PickerInput,
  type ProviderEntry,
} from "./picker";
import type { Account, ModelInfo, ProviderCatalog, ProviderInfo } from "./types";

const NOW = Date.parse("2026-11-26T12:00:00Z");

function model(id: string, name: string, extra: Partial<ModelInfo> = {}): ModelInfo {
  return { id, name, description: "", efforts: [], default_effort: null, options: [], is_default: false, ...extra };
}

const OPUS = model("opus", "Opus 5.5", {
  efforts: ["low", "medium", "high"],
  default_effort: "high",
  options: [{ key: "fast", label: "Fast mode", description: "Faster answers" }],
});
const SONNET = model("sonnet", "Sonnet 5.5", { efforts: ["low", "medium", "high"], default_effort: "medium" });
const SOL = model("gpt-6.1-sol", "6.1 Sol", { efforts: ["low", "medium", "high", "xhigh"], default_effort: "medium" });
const ROUTED = model("some/model", "Some model");
const CURSOR_DEFAULT = model("default", "Default");

const CATALOG: ProviderCatalog[] = [
  { provider: "claude", name: "Claude Code", models: [OPUS, SONNET] },
  { provider: "codex", name: "Codex", models: [SOL] },
  { provider: "openrouter", name: "OpenRouter", models: [ROUTED] },
];

function account(id: string, provider: string, label: string, extra: Partial<Account> = {}): Account {
  return {
    id,
    provider,
    kind: "subscription",
    label,
    identity: null,
    usage: [],
    exhausted_until: null,
    paused: false,
    created_at: "2026-01-01T00:00:00Z",
    ...extra,
  };
}

const ACCOUNTS: Account[] = [
  account("a4", "openrouter", "OpenRouter", { kind: "api_key" }),
  account("a1", "claude", "Personal"),
  account("a2", "claude", "Work", { exhausted_until: "2026-11-26T13:00:00Z" }),
  account("a3", "codex", "ChatGPT"),
];

const PROGRAMS: ProviderInfo[] = [
  { id: "claude", name: "Claude Code", several_accounts: true },
  { id: "codex", name: "Codex", several_accounts: true },
  { id: "antigravity", name: "Antigravity", several_accounts: false },
  { id: "cursor", name: "Cursor", several_accounts: false, untried: true },
];

const PROFILES = [
  {
    alias: "coder",
    rows: [
      { provider: "claude", model: "opus", effort: "high" },
      { provider: "codex", model: "gpt-6.1-sol", effort: "high" },
    ],
    accounts: null,
  },
];

function input(extra: Partial<PickerInput> = {}): PickerInput {
  return {
    catalog: CATALOG,
    accounts: ACCOUNTS,
    profiles: PROFILES,
    programs: PROGRAMS,
    machine: null,
    target: { provider: "claude", model: "opus", effort: "high" },
    profile: null,
    account: null,
    now: NOW,
    ...extra,
  };
}

const providers = (column: ReturnType<typeof pickerColumn>) =>
  column.filter((entry): entry is ProviderEntry => entry.kind === "provider");

describe("the column", () => {
  it("has the Model Profiles first, then each provider, one entry per account where it has several", () => {
    const column = pickerColumn(input());
    expect(column.map((entry) => entry.key)).toEqual([
      PROFILES_KEY,
      "claude:auto",
      "claude:a1",
      "claude:a2",
      "codex",
      "openrouter",
      "antigravity",
    ]);
  });

  it("puts initials on the marks of a provider with several accounts, Automatic first", () => {
    const claude = providers(pickerColumn(input())).filter((entry) => entry.provider === "claude");
    expect(claude.map((entry) => [entry.badge, entry.label])).toEqual([
      ["AU", `Claude Code · ${AUTOMATIC}`],
      ["PE", "Claude Code · Personal"],
      ["WO", "Claude Code · Work: Limited. Its limit is reached for now."],
    ]);
    // One account (or a key): no badge.
    const codex = providers(pickerColumn(input())).find((entry) => entry.provider === "codex")!;
    expect(codex.badge).toBeNull();
  });

  it("dims an account out of usage, and a program not signed in, with T3 Code's tooltip", () => {
    const column = providers(pickerColumn(input()));
    expect(column.find((entry) => entry.key === "claude:a2")).toMatchObject({ dimmed: true, ready: true });
    expect(column.find((entry) => entry.key === "antigravity")).toMatchObject({
      dimmed: true,
      ready: false,
      signedOut: true,
      label: "Antigravity: Not ready. Not signed in.",
    });
  });

  it("leaves out a program nobody has tried that is not signed in", () => {
    expect(pickerColumn(input()).some((entry) => entry.key === "cursor")).toBe(false);
  });

  it("marks a program nobody has tried yet once it is signed in", () => {
    const catalog = [...CATALOG, { provider: "cursor", name: "Cursor", models: [CURSOR_DEFAULT] }];
    const accounts = [...ACCOUNTS, account("c1", "cursor", "Cursor")];
    const cursor = providers(pickerColumn(input({ catalog, accounts }))).find((entry) => entry.provider === "cursor")!;
    expect(cursor.untried).toBe(true);
    const rows = pickerRows(input({ catalog, accounts }), pickerColumn(input({ catalog, accounts })), "cursor");
    expect(rows.map((row) => row.kind === "model" && row.tag)).toEqual(["Untried"]);
  });

  it("shows missing tried providers dimmed for another computer, naming that computer", () => {
    const column = providers(pickerColumn(input({ machine: "server", machineName: "raca-server" })));
    expect(column.find((entry) => entry.key === "antigravity")).toMatchObject({
      dimmed: true,
      ready: false,
      signedOut: true,
      label: "Antigravity: Not ready on raca-server. Not signed in.",
    });
    expect(column.some((entry) => entry.key === "cursor")).toBe(false);
    const missing = providers(
      pickerColumn(input({ machine: "server", machineName: "raca-server", notInstalled: ["antigravity"] })),
    );
    expect(missing.find((entry) => entry.key === "antigravity")?.label).toBe(
      "Antigravity: Not ready on raca-server. Not installed.",
    );
  });

  it("opens at the chosen account's entry, at Automatic, or at the profiles", () => {
    const column = pickerColumn(input());
    expect(selectedEntry(column, { target: CATALOG_TARGET, profile: null, account: "a1" })).toBe("claude:a1");
    expect(selectedEntry(column, { target: CATALOG_TARGET, profile: null, account: null })).toBe("claude:auto");
    expect(selectedEntry(column, { target: { provider: "codex", model: "gpt-6.1-sol" }, profile: null, account: "a3" })).toBe(
      "codex",
    );
    expect(selectedEntry(column, { target: CATALOG_TARGET, profile: "coder", account: null })).toBe(PROFILES_KEY);
    expect(selectedEntry(column, { target: null, profile: null, account: null })).toBe("claude:auto");
  });
});

const CATALOG_TARGET = { provider: "claude", model: "opus", effort: "high" };

describe("the rows", () => {
  it("lists a provider's models, the chosen one ticked under its own entry only", () => {
    const given = input({ account: "a1" });
    const column = pickerColumn(given);
    const personal = pickerRows(given, column, "claude:a1");
    expect(personal.map((row) => row.kind === "model" && [row.name, row.selected, row.badge, row.account])).toEqual([
      ["Opus 5.5", true, "PE", "a1"],
      ["Sonnet 5.5", false, "PE", "a1"],
    ]);
    const automatic = pickerRows(given, column, "claude:auto");
    expect(automatic.map((row) => row.selected)).toEqual([false, false]);
  });

  it("lists the profiles with their models, muted", () => {
    const rows = pickerRows(input({ profile: "coder" }), pickerColumn(input()), PROFILES_KEY);
    expect(rows).toEqual([
      {
        kind: "profile",
        key: "profile/coder",
        alias: "coder",
        detail: "Opus 5.5 · high  →  6.1 Sol · high",
        selected: true,
      },
    ]);
  });

  it("says the program's own choice for a program that offers only Default", () => {
    const catalog = [{ provider: "antigravity", name: "Antigravity", models: [CURSOR_DEFAULT] }];
    const given = input({ catalog, accounts: [account("g1", "antigravity", "Google")], target: null });
    const rows = pickerRows(given, pickerColumn(given), "antigravity");
    expect(rows.map((row) => row.kind === "model" && row.detail)).toEqual(["The program's own choice"]);
  });

  it("searches the profiles and every provider once, by name, id or provider", () => {
    const given = input();
    const column = pickerColumn(given);
    const found = (query: string) =>
      searchRows(given, column, query, "claude:a1").map((row) => (row.kind === "profile" ? `profile ${row.alias}` : `${row.key}`));
    expect(found("5.5")).toEqual(["claude:a1/opus", "claude:a1/sonnet"]);
    expect(found("codex")).toEqual(["codex/gpt-6.1-sol"]);
    // ("Claude Code" has it too.)
    expect(found("cod")).toEqual(["profile coder", "claude:a1/opus", "claude:a1/sonnet", "codex/gpt-6.1-sol"]);
    expect(found("opus 5")).toEqual(["claude:a1/opus"]);
    expect(found("nothing like it")).toEqual([]);
    // A search names each row's provider.
    const row = searchRows(given, column, "sol", PROFILES_KEY)[0]!;
    expect(row.kind === "model" && row.detail).toBe("Codex");
  });

  it("says what an empty list means", () => {
    expect(emptyWords(PROFILES_KEY, false, null)).toBe(NO_PROFILES);
    expect(emptyWords("claude", true, null)).toBe(NO_MODELS);
    expect(emptyWords("codex", false, null)).toBe(NO_MODELS);
    expect(emptyWords("antigravity", false, null, true)).toBe("");
    expect(emptyWords("x", false, "server")).toMatch(/^No account is connected on that computer yet/);
  });
});

describe("the notices", () => {
  it("offers to set up a program that is not signed in, by its sign-in", () => {
    const column = pickerColumn(input());
    expect(pickerNotices(input(), column, "antigravity")).toEqual([
      {
        text: "Antigravity is not signed in on this computer.",
        action: { kind: "sign_in", provider: "antigravity", label: "Set up Antigravity" },
      },
    ]);
    // On another computer: names that computer and offers install or sign-in when permitted.
    const remote = input({ machine: "server", machineName: "raca-server", canInstall: true, canSignIn: true });
    expect(pickerNotices(remote, pickerColumn(remote), "antigravity")).toEqual([
      {
        text: "Antigravity is not signed in on raca-server.",
        action: { kind: "sign_in", provider: "antigravity", label: "Set up Antigravity" },
      },
    ]);
    const remoteMissing = { ...remote, notInstalled: ["antigravity"] };
    expect(pickerNotices(remoteMissing, pickerColumn(remoteMissing), "antigravity")).toEqual([
      {
        text: "Antigravity is not installed on raca-server.",
        action: { kind: "install", provider: "antigravity", label: "Install…" },
      },
    ]);
    // When a device cannot install or sign in on that computer, only the explanation is shown.
    const lookOnly = { ...remoteMissing, canInstall: false, canSignIn: false };
    expect(pickerNotices(lookOnly, pickerColumn(lookOnly), "antigravity")).toEqual([
      { text: "Antigravity is not installed on raca-server.", action: null },
    ]);
  });

  it("sends an account out of usage, or a key not used, to the provider's setup in Settings", () => {
    const column = pickerColumn(input());
    expect(pickerNotices(input(), column, "claude:a2")).toEqual([
      {
        text: "This account is not used for now: Octet moves on to another one.",
        action: { kind: "settings", label: "Open provider setup" },
      },
    ]);
    const keyPaused = [account("a4", "openrouter", "OpenRouter", { kind: "api_key", paused: true }), ...ACCOUNTS.slice(1)];
    const given = input({ accounts: keyPaused });
    expect(pickerNotices(given, pickerColumn(given), "openrouter")).toEqual([
      { text: "This key is not used for now.", action: { kind: "settings", label: "Open provider setup" } },
    ]);
    // Another computer's accounts are managed there: no button.
    const there = input({ accounts: keyPaused, machine: "server" });
    expect(pickerNotices(there, pickerColumn(there), "openrouter")[0]!.action).toBeNull();
  });

  it("has nothing to say about a provider that is ready", () => {
    expect(pickerNotices(input(), pickerColumn(input()), "codex")).toEqual([]);
  });

  it("says a thread on a profile moves between its accounts by itself", () => {
    const given = input({ profile: "coder" });
    expect(pickerNotices(given, pickerColumn(given), PROFILES_KEY)).toEqual([
      { text: `This thread follows “coder”. ${PROFILE_MOVES}`, action: null },
    ]);
  });
});

describe("the effort column", () => {
  it("lists the model's efforts, the default marked and the chosen one ticked, then its options", () => {
    expect(effortColumn(CATALOG, { provider: "claude", model: "opus", effort: "low", options: { fast: true } })).toEqual({
      title: "Effort",
      model: "Opus 5.5",
      efforts: [
        { effort: "low", label: "Low", isDefault: false, selected: true },
        { effort: "medium", label: "Medium", isDefault: true, selected: false },
        { effort: "high", label: "High", isDefault: false, selected: false },
      ],
      options: [{ key: "fast", label: "Fast mode", description: "Faster answers", on: true }],
      empty: null,
    });
  });

  it("takes the default effort when none is chosen, and says Extra high", () => {
    const view = effortColumn(CATALOG, { provider: "codex", model: "gpt-6.1-sol" });
    expect(view.efforts.filter((entry) => entry.selected).map((entry) => entry.effort)).toEqual(["medium"]);
    expect(view.efforts.map((entry) => entry.label)).toEqual(["Low", "Medium", "High", "Extra high"]);
    // Even when a model declares no vendor default or a non-medium default, null/missing effort selects medium.
    const noDefault = model("no-default", "No Default", { efforts: ["low", "medium", "high"], default_effort: null });
    const withNoDefault = [...CATALOG, { provider: "anthropic", name: "Anthropic API", models: [noDefault] }];
    const nullView = effortColumn(withNoDefault, { provider: "anthropic", model: "no-default", effort: null });
    expect(nullView.efforts.find((entry) => entry.selected)?.effort).toBe("medium");
    expect(nullView.efforts.find((entry) => entry.isDefault)?.effort).toBe("medium");
  });

  it("resolves defaultEffortFor: medium wins, then valid vendor default, then middle, else null", () => {
    expect(defaultEffortFor(OPUS)).toBe("medium");
    expect(defaultEffortFor(model("m", "M", { efforts: ["low", "medium", "high"], default_effort: null }))).toBe("medium");
    expect(defaultEffortFor(model("m", "M", { efforts: ["low", "high"], default_effort: "low" }))).toBe("low");
    expect(defaultEffortFor(model("m", "M", { efforts: ["low", "high", "xhigh"], default_effort: null }))).toBe("high");
    expect(defaultEffortFor(model("m", "M", { efforts: ["low", "high"], default_effort: "invalid" }))).toBe("high");
    expect(defaultEffortFor(ROUTED)).toBeNull();
    expect(defaultEffortFor(null)).toBeNull();
  });

  it("says No effort levels for a model with neither", () => {
    expect(effortColumn(CATALOG, { provider: "openrouter", model: "some/model" }).empty).toBe(NO_EFFORTS);
    expect(effortColumn(CATALOG, null).empty).toBe(NO_EFFORTS);
  });

  it("shows a thread kept on one of Antigravity's variants as its family, with that level as the effort", () => {
    const NEON = model("gemini-4-neon", "Gemini 4 Neon", { efforts: ["low", "medium", "high", "xhigh"] });
    const ORCHESTRATOR = model("gemini-pro-orchestrator", "Gemini Pro Orchestrator");
    const catalog = [...CATALOG, { provider: "antigravity", name: "Antigravity", models: [model("default", "Default"), NEON, ORCHESTRATOR] }];
    const accounts = [...ACCOUNTS, account("a6", "antigravity", "Google")];
    const kept = { provider: "antigravity", model: "gemini-4-neon-xhigh" };
    const given = input({ catalog, accounts, target: kept });
    // The effort column: the family's, its level ticked.
    const view = effortColumn(catalog, kept);
    expect(view.model).toBe("Gemini 4 Neon");
    expect(view.efforts.filter((entry) => entry.selected).map((entry) => entry.label)).toEqual(["Extra high"]);
    // The trigger, and the family's row ticked in the list.
    expect(triggerWords(given)).toMatchObject({ model: "Gemini 4 Neon", effort: "Extra high", label: "Gemini 4 Neon, Extra high" });
    const rows = pickerRows(given, pickerColumn(given), "antigravity");
    expect(rows.map((row) => row.kind === "model" && [row.name, row.selected])).toEqual([
      ["Default", false],
      ["Gemini 4 Neon", true],
      ["Gemini Pro Orchestrator", false],
    ]);
    // The thread's own effort comes first; a level the family lacks, or an id that is no variant, stays as kept.
    expect(effortColumn(catalog, { ...kept, effort: "low" }).efforts.find((entry) => entry.selected)?.effort).toBe("low");
    expect(triggerWords(input({ catalog, accounts, target: { provider: "antigravity", model: "gemini-pro-orchestrator-high" } }))).toMatchObject({
      model: "gemini-pro-orchestrator-high",
      effort: null,
    });
  });

  it("names efforts as words", () => {
    expect(["low", "xhigh", "max", "minimal", "very_high"].map(effortWord)).toEqual(["Low", "Extra high", "Max", "Minimal", "Very high"]);
  });

  it("always sets effort to medium on a new model, and preserves valid effort when re-clicking the same model", () => {
    const before = { provider: "claude", model: "opus", effort: "high", options: { fast: true } };
    // Selecting a new model on the same provider resets effort to medium and drops options it lacks.
    expect(withModel("claude", SONNET, before)).toEqual({ provider: "claude", model: "sonnet", effort: "medium", options: {} });
    // Selecting a new model on a different provider resets effort to medium and clears options.
    expect(withModel("codex", SOL, before)).toEqual({ provider: "codex", model: "gpt-6.1-sol", effort: "medium", options: {} });
    // Switching back from Sonnet to Opus also sets effort to medium while preserving matching same-provider options.
    expect(withModel("claude", OPUS, { ...before, model: "sonnet" })).toEqual({
      provider: "claude",
      model: "opus",
      effort: "medium",
      options: { fast: true },
    });
    // Re-clicking the already-selected model preserves its valid effort and options.
    expect(withModel("claude", OPUS, before)).toEqual(before);
    // A model with no efforts gets effort: null.
    expect(withModel("openrouter", ROUTED, before)).toEqual({ provider: "openrouter", model: "some/model", effort: null, options: {} });
  });
});

describe("the header over the list", () => {
  const header = (key: string, extra: Partial<PickerInput> = {}, searching = false) => {
    const given = input(extra);
    return listHeader(given, pickerColumn(given), key, searching);
  };

  it("names a subscription and its account, an API key, and Octet's pick among several", () => {
    expect(header(entryKey("codex", null))).toEqual({ title: "Codex", detail: "Subscription · ChatGPT" });
    expect(header(entryKey("claude", "a1"))).toEqual({ title: "Claude Code", detail: "Subscription · Personal" });
    expect(header(entryKey("claude", "auto"))).toEqual({ title: "Claude Code", detail: AUTOMATIC_ABOUT });
    expect(header(entryKey("openrouter", null))).toEqual({ title: "OpenRouter", detail: API_KEY_WORDS });
    expect(API_KEY_WORDS).toBe("API key · paid per use");
    expect(AUTOMATIC_ABOUT).toBe("Octet picks the account");
  });

  it("does not repeat the provider's name as the account", () => {
    const accounts = [account("c1", "codex", "Codex")];
    expect(header(entryKey("codex", null), { accounts })).toEqual({ title: "Codex", detail: SUBSCRIPTION });
    expect(header(entryKey("codex", null), { accounts: [account("c1", "codex", " codex ")] })).toEqual({ title: "Codex", detail: SUBSCRIPTION });
  });

  it("names the Model Profiles alone, and nothing beside a program that is not signed in", () => {
    expect(header(PROFILES_KEY)).toEqual({ title: "Model Profiles", detail: null });
    expect(header(entryKey("antigravity", null))).toEqual({ title: "Antigravity", detail: null });
  });

  it("is not there while searching", () => {
    expect(header(entryKey("codex", null), {}, true)).toBeNull();
    expect(header(PROFILES_KEY, {}, true)).toBeNull();
  });

  it("claims nothing where the kind is not known, and says Octet picks among mixed kinds", () => {
    // No accounts known (another computer's models without its accounts).
    expect(header(entryKey("codex", null), { accounts: [] })).toEqual({ title: "Codex", detail: null });
    const unsaid = [{ ...account("c1", "codex", "Work"), kind: undefined as unknown as Account["kind"] }];
    expect(header(entryKey("codex", null), { accounts: unsaid })).toEqual({ title: "Codex", detail: null });
    // A subscription and an API key under one provider: each entry says its own.
    const mixed = [...ACCOUNTS, account("a5", "claude", "Anthropic key", { kind: "api_key" })];
    expect(header(entryKey("claude", "auto"), { accounts: mixed })).toEqual({ title: "Claude Code", detail: AUTOMATIC_ABOUT });
    expect(header(entryKey("claude", "a5"), { accounts: mixed })).toEqual({ title: "Claude Code", detail: API_KEY_WORDS });
    expect(header(entryKey("claude", "a2"), { accounts: mixed })).toEqual({ title: "Claude Code", detail: "Subscription · Work" });
    expect(kindOf(mixed.filter((entry) => entry.provider === "claude"))).toBeNull();
    expect(kindOf([])).toBeNull();
  });
});

describe("the trigger", () => {
  it("says the model and its effort", () => {
    expect(triggerWords(input())).toMatchObject({
      provider: "claude",
      model: "Opus 5.5",
      effort: "High",
      badge: null,
      label: "Opus 5.5, High",
      // Both of Claude Code's accounts are subscriptions.
      title: `Opus 5.5 · High · ${AUTOMATIC} · ${SUBSCRIPTION}`,
      api: false,
    });
  });

  it("puts the account's initials on the mark only for an account chosen among several", () => {
    expect(triggerWords(input({ account: "a1" }))).toMatchObject({ badge: "PE", title: "Opus 5.5 · High · Personal · Subscription" });
    expect(triggerWords(input({ target: { provider: "codex", model: "gpt-6.1-sol" }, account: "a3" }))).toMatchObject({
      badge: null,
      effort: "Medium",
      title: "6.1 Sol · Medium · Subscription",
    });
  });

  it("says API after the effort for a thread on an API key, and which kind it is in the tooltip", () => {
    // The provider's only account is an API key.
    expect(triggerWords(input({ target: { provider: "openrouter", model: "some/model" } }))).toMatchObject({
      api: true,
      label: `Some model, ${API_MARK}`,
      title: `Some model · ${PAID_PER_USE}`,
    });
    // The thread's own account decides among accounts of mixed kinds.
    const mixed = [...ACCOUNTS, account("a5", "claude", "Anthropic key", { kind: "api_key" })];
    expect(triggerWords(input({ accounts: mixed, account: "a5" }))).toMatchObject({
      api: true,
      title: `Opus 5.5 · High · Anthropic key · ${PAID_PER_USE}`,
    });
    expect(triggerWords(input({ accounts: mixed, account: "a1" }))).toMatchObject({
      api: false,
      title: `Opus 5.5 · High · Personal · ${SUBSCRIPTION}`,
    });
    // Mixed kinds and Octet picks: nothing is claimed.
    expect(triggerWords(input({ accounts: mixed }))).toMatchObject({ api: false, title: `Opus 5.5 · High · ${AUTOMATIC}` });
    // Every one of the provider's accounts an API key: so is the thread's.
    const keys = [account("k1", "claude", "One", { kind: "api_key" }), account("k2", "claude", "Two", { kind: "api_key" })];
    expect(triggerWords(input({ accounts: keys }))).toMatchObject({ api: true, title: `Opus 5.5 · High · ${AUTOMATIC} · ${PAID_PER_USE}` });
  });

  it("says neither kind for a thread on a profile, nor where no account is known", () => {
    expect(triggerWords(input({ profile: "coder", target: { provider: "openrouter", model: "some/model" } }))).toMatchObject({
      api: false,
      title: "Model Profile “coder” · Some model",
    });
    expect(triggerWords(input({ accounts: [] }))).toMatchObject({ api: false, title: "Opus 5.5 · High" });
    // Another computer that does not say what kind its accounts are.
    const unsaid = [{ ...account("x1", "claude", "Personal"), kind: undefined as unknown as Account["kind"] }];
    expect(triggerWords(input({ accounts: unsaid }))).toMatchObject({ api: false, title: "Opus 5.5 · High" });
  });

  it("names the profile in front, and the fast option", () => {
    expect(triggerWords(input({ profile: "coder", target: { ...CATALOG_TARGET, options: { fast: true } } }))).toMatchObject({
      profile: "coder",
      model: "Opus 5.5",
      fast: true,
      label: "coder, Opus 5.5, High, Fast",
      title: "Model Profile “coder” · Opus 5.5 · High · Fast",
    });
  });

  it("says Choose model while nothing is chosen, Medium for null effort on models with efforts, and no effort for a model without", () => {
    expect(triggerWords(input({ target: null }))).toMatchObject({ provider: null, model: "Choose model", label: "Choose model" });
    expect(triggerWords(input({ target: { provider: "claude", model: "opus", effort: null } }))).toMatchObject({
      model: "Opus 5.5",
      effort: "Medium",
      label: "Opus 5.5, Medium",
    });
    const noDefault = model("claude-opus-5-5", "Opus 5.5", { efforts: ["low", "medium", "high"], default_effort: null });
    const catalog = [{ provider: "claude", name: "Claude Code", models: [noDefault] }];
    expect(triggerWords(input({ catalog, target: { provider: "claude", model: "claude-opus-5-5" } }))).toMatchObject({
      model: "Opus 5.5",
      effort: "Medium",
      label: "Opus 5.5, Medium",
    });
    expect(triggerWords(input({ target: { provider: "openrouter", model: "some/model" } }))).toMatchObject({
      model: "Some model",
      effort: null,
    });
  });
});

describe("the keys", () => {
  it("goes from the search to the column with Left (while empty) or Shift+Tab, and to the effort column with Right at the end", () => {
    expect(pickerMove("search", { key: "ArrowLeft", empty: true }, 0, 3)).toEqual({ to: "sidebar" });
    expect(pickerMove("search", { key: "ArrowLeft", empty: false }, 0, 3)).toBeNull();
    expect(pickerMove("search", { key: "Tab", shift: true }, 0, 3)).toEqual({ to: "sidebar" });
    expect(pickerMove("search", { key: "ArrowRight", atEnd: true }, 0, 3)).toEqual({ to: "effort" });
    expect(pickerMove("search", { key: "ArrowRight", atEnd: false }, 0, 3)).toBeNull();
  });

  it("moves along the list with Up and Down, going round, and picks with Enter", () => {
    expect(pickerMove("search", { key: "ArrowDown" }, 2, 3)).toEqual({ highlight: 0 });
    expect(pickerMove("search", { key: "ArrowUp" }, 0, 3)).toEqual({ highlight: 2 });
    expect(pickerMove("search", { key: "ArrowDown" }, -1, 3)).toEqual({ highlight: 0 });
    expect(pickerMove("search", { key: "Enter" }, 1, 3)).toEqual({ pick: true });
    expect(pickerMove("search", { key: "Enter" }, -1, 0)).toBeNull();
  });

  it("goes back to the search from the column with Right, and from the effort column with Left", () => {
    expect(pickerMove("sidebar", { key: "ArrowRight" }, 0, 3)).toEqual({ to: "search" });
    expect(pickerMove("sidebar", { key: "ArrowDown" }, 0, 3)).toEqual({ entry: "next" });
    expect(pickerMove("effort", { key: "ArrowLeft" }, 0, 3)).toEqual({ to: "search" });
  });

  it("opens the previous or next entry with Ctrl+Shift+Up/Down, and picks a row with Ctrl+1…9", () => {
    expect(pickerMove("effort", { key: "ArrowDown", ctrl: true, shift: true }, 0, 3)).toEqual({ entry: "next" });
    expect(pickerMove("search", { key: "ArrowUp", ctrl: true, shift: true }, 0, 3)).toEqual({ entry: "previous" });
    expect(pickerMove("search", { key: "2", ctrl: true }, 0, 3)).toEqual({ jump: 1 });
    expect(pickerMove("search", { key: "9", ctrl: true }, 0, 3)).toBeNull();
  });

  it("finds the next and previous entry, going round", () => {
    const column = pickerColumn(input());
    expect(nextEntry(column, PROFILES_KEY, "next")).toBe(entryKey("claude", "auto"));
    expect(nextEntry(column, PROFILES_KEY, "previous")).toBe("antigravity");
    expect(nextEntry(column, "antigravity", "next")).toBe(PROFILES_KEY);
  });
});
