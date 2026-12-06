// What the model picker under the message box lists, as T3 Code's
// ModelPickerContent lays it out (MIT, see THIRD-PARTY-NOTICES.md): a narrow
// column on the left (Model Profiles first, in the place of T3 Code's
// Favorites, then one mark per provider, one per account where a provider has
// several), the list of what that entry offers, the effort column beside it,
// and a line of notices under the list. No screen in here, so it is tested on
// its own (picker.test.ts); components/ModelPicker.tsx draws it.

import { pickerInstallNotice } from "./providerinstall";
import { isUntried, UNTRIED_BADGE } from "./accounts";
import { asListed, isExhausted, isProgramsChoice, modelName, PROGRAMS_CHOICE, profileSummary } from "./format";
import { defaultEffortFor } from "./profilerows";
import { initials } from "./providericon";
import type { Account, ModelInfo, ModelOption, Profile, ProviderCatalog, ProviderInfo, Target } from "./types";

export { defaultEffortFor };

/** The column's first entry: the Model Profiles. */
export const PROFILES_KEY = "profiles";
export const PROFILES_LABEL = "Model Profiles";
/** The entry of a provider with several accounts that lets Octet pick the account. */
export const AUTOMATIC = "Automatic";
export const AUTOMATIC_ABOUT = "Octet picks the account";
/** Under the list of a thread on a profile. */
export const PROFILE_MOVES = "It moves between its accounts by itself.";
export const NO_PROFILES = "No profiles yet";
export const NO_MODELS = "No models found";
export const NO_EFFORTS = "No effort levels";
export const SEARCH_PLACEHOLDER = "Search models...";
/** What a Model Profile is: in the tooltip of the way to make one. */
export const PROFILE_ABOUT =
  "A Model Profile is a priority list of models. A thread on a profile keeps working when a model or account runs out: it moves on to the next one by itself.";

/** What the picker is given. */
export interface PickerInput {
  catalog: readonly ProviderCatalog[];
  accounts: readonly Account[];
  profiles: readonly Profile[];
  /** The programs this Octet knows of (signed in or not); missing: not known yet. */
  programs: readonly ProviderInfo[] | undefined;
  /** The other computer whose models these are; `null`: this one. */
  machine: string | null;
  /** The other computer's display name (for notices and tooltips); omitted/null for this computer. */
  machineName?: string | null;
  /** The programs that are not installed on this computer or the selected remote computer (capability `provider_install`), by id; missing: none known. */
  notInstalled?: readonly string[];
  /** Whether Octet can install programs on `machine` (defaults to `machine === null`). */
  canInstall?: boolean;
  /** Whether this window can start sign-in on `machine` (defaults to `true`). */
  canSignIn?: boolean;
  target: Target | null;
  profile: string | null;
  account: string | null;
  now?: number;
}

/** One entry of the column on the left. */
export type ColumnEntry =
  | { kind: "profiles"; key: typeof PROFILES_KEY; label: string }
  | {
      kind: "provider";
      key: string;
      provider: string;
      /** What the provider is called. */
      name: string;
      /** The account this entry stands for; `null`: Octet picks (or the provider has one). */
      account: string | null;
      /** Two letters on the mark's corner, where a provider has several accounts. */
      badge: string | null;
      /** The tooltip, on the left: the name, and why it is not ready. */
      label: string;
      /** It can be used as it is. */
      ready: boolean;
      /** Drawn dimmed (not signed in, or out of usage for now). */
      dimmed: boolean;
      /** Nobody has tried it with the real program yet. */
      untried: boolean;
      /** Not signed in here: the notice offers to set it up. */
      signedOut: boolean;
    };

export type ProviderEntry = Extract<ColumnEntry, { kind: "provider" }>;

/** The key of a provider's entry: the provider, or the provider and an account. */
export function entryKey(provider: string, account: string | "auto" | null): string {
  return account === null ? provider : `${provider}:${account}`;
}

/** Why an account cannot be used just now, as T3 Code says it on the column's tooltip. */
function outWords(account: Account, now: number): string | null {
  if (account.paused) return "Limited. Set aside until you resume it.";
  if (isExhausted(account, now)) return "Limited. Its limit is reached for now.";
  return null;
}

/**
 * The column: Model Profiles first, then each provider with models, in the
 * catalog's order. A provider with several accounts has "Automatic" first,
 * then one entry per account with its initials on the mark. On this computer
 * a program that has been tried but is not signed in comes last, dimmed, to
 * be set up from its notice.
 */
export function pickerColumn(input: PickerInput): ColumnEntry[] {
  const now = input.now ?? Date.now();
  const entries: ColumnEntry[] = [{ kind: "profiles", key: PROFILES_KEY, label: PROFILES_LABEL }];
  for (const provider of input.catalog) {
    const mine = input.accounts.filter((entry) => entry.provider === provider.provider);
    const untried = isUntried(input.programs, provider.provider);
    if (mine.length < 2) {
      const only = mine[0];
      const out = only !== undefined ? outWords(only, now) : null;
      entries.push({
        kind: "provider",
        key: entryKey(provider.provider, null),
        provider: provider.provider,
        name: provider.name,
        account: null,
        badge: null,
        label: out !== null ? `${provider.name}: ${out}` : provider.name,
        ready: true,
        dimmed: out !== null,
        untried,
        signedOut: false,
      });
      continue;
    }
    entries.push({
      kind: "provider",
      key: entryKey(provider.provider, "auto"),
      provider: provider.provider,
      name: provider.name,
      account: null,
      badge: initials(AUTOMATIC),
      label: `${provider.name} · ${AUTOMATIC}`,
      ready: true,
      dimmed: false,
      untried,
      signedOut: false,
    });
    for (const account of mine) {
      const out = outWords(account, now);
      entries.push({
        kind: "provider",
        key: entryKey(provider.provider, account.id),
        provider: provider.provider,
        name: provider.name,
        account: account.id,
        badge: initials(account.label),
        label: out !== null ? `${provider.name} · ${account.label}: ${out}` : `${provider.name} · ${account.label}`,
        ready: true,
        dimmed: out !== null,
        untried,
        signedOut: false,
      });
    }
  }
  // Tried programs that are not connected on the selected computer come last, dimmed,
  // so it is clear why their models are absent (e.g. not installed or not signed in on a remote PC).
  const where = input.machine === null ? null : (input.machineName?.trim() || "that computer");
  for (const program of input.programs ?? []) {
    if (program.untried === true) continue;
    if (input.catalog.some((entry) => entry.provider === program.id)) continue;
    const reason = (input.notInstalled ?? []).includes(program.id) ? "Not installed" : "Not signed in";
    entries.push({
      kind: "provider",
      key: entryKey(program.id, null),
      provider: program.id,
      name: program.name,
      account: null,
      badge: null,
      label:
        where === null
          ? `${program.name}: Not ready. ${reason}.`
          : `${program.name}: Not ready on ${where}. ${reason}.`,
      ready: false,
      dimmed: true,
      untried: false,
      signedOut: true,
    });
  }
  return entries;
}

/** The entry the picker opens at: the profiles for a thread on one, else the model's provider (and account). */
export function selectedEntry(column: readonly ColumnEntry[], input: Pick<PickerInput, "target" | "profile" | "account">): string {
  if (input.profile !== null) return PROFILES_KEY;
  const provider = input.target?.provider;
  if (provider === undefined) return column.find((entry) => entry.kind === "provider" && entry.ready)?.key ?? PROFILES_KEY;
  const ofProvider = column.filter((entry): entry is ProviderEntry => entry.kind === "provider" && entry.provider === provider);
  const exact = ofProvider.find((entry) => entry.account !== null && entry.account === input.account);
  return (exact ?? ofProvider[0])?.key ?? PROFILES_KEY;
}

/** One row of the list. */
export type PickerRow =
  | { kind: "profile"; key: string; alias: string; detail: string; selected: boolean }
  | {
      kind: "model";
      key: string;
      provider: string;
      providerName: string;
      /** The account chosen with the model; `null`: Octet picks. */
      account: string | null;
      /** The entry's initials, on the provider's mark. */
      badge: string | null;
      model: ModelInfo;
      name: string;
      /** Said small after the name (the program's own choice, or the provider in a search). */
      detail: string | null;
      selected: boolean;
      /** The badge at the end: "Untried" for a program nobody has tried yet. */
      tag: string | null;
    };

function modelRows(
  provider: ProviderCatalog,
  entry: ProviderEntry,
  input: Pick<PickerInput, "target" | "profile" | "account">,
  inSearch: boolean,
): PickerRow[] {
  // A thread kept on a family's variant has the family's row selected.
  const target = input.target !== null ? asListed([provider], input.target) : null;
  return provider.models.map((model) => ({
    kind: "model" as const,
    key: `${entry.key}/${model.id}`,
    provider: provider.provider,
    providerName: provider.name,
    account: entry.account,
    badge: entry.badge,
    model,
    name: model.name,
    detail: isProgramsChoice(provider, model.id)
      ? inSearch
        ? `${provider.name} · ${PROGRAMS_CHOICE}`
        : PROGRAMS_CHOICE.charAt(0).toUpperCase() + PROGRAMS_CHOICE.slice(1)
      : inSearch
        ? provider.name
        : null,
    selected:
      input.profile === null &&
      target?.provider === provider.provider &&
      target.model === model.id &&
      (entry.account === null ? input.account === null || entry.badge === null : entry.account === input.account),
    tag: entry.untried ? UNTRIED_BADGE : null,
  }));
}

/** The rows the list shows for an entry of the column. */
export function pickerRows(input: PickerInput, column: readonly ColumnEntry[], key: string): PickerRow[] {
  if (key === PROFILES_KEY) {
    return input.profiles.map((profile) => ({
      kind: "profile" as const,
      key: `profile/${profile.alias}`,
      alias: profile.alias,
      detail: profileSummary(input.catalog, profile),
      selected: input.profile === profile.alias,
    }));
  }
  const entry = column.find((candidate): candidate is ProviderEntry => candidate.kind === "provider" && candidate.key === key);
  const provider = entry !== undefined ? input.catalog.find((candidate) => candidate.provider === entry.provider) : undefined;
  if (entry === undefined || provider === undefined) return [];
  return modelRows(provider, entry, input, false);
}

/** Every word typed is somewhere in what a row is called. */
function matches(query: string, ...said: string[]): boolean {
  const words = query.toLowerCase().split(/\s+/u).filter(Boolean);
  const haystack = said.join(" ").toLowerCase();
  return words.every((word) => haystack.includes(word));
}

/**
 * A search: the profiles and every provider's models that match, each
 * provider once. A provider's rows go with the account entry that is open
 * (or chosen), else with "Automatic".
 */
export function searchRows(input: PickerInput, column: readonly ColumnEntry[], query: string, open: string): PickerRow[] {
  const rows: PickerRow[] = [];
  for (const profile of input.profiles) {
    if (!matches(query, profile.alias, PROFILES_LABEL)) continue;
    rows.push({
      kind: "profile",
      key: `profile/${profile.alias}`,
      alias: profile.alias,
      detail: profileSummary(input.catalog, profile),
      selected: input.profile === profile.alias,
    });
  }
  const chosen = selectedEntry(column, input);
  for (const provider of input.catalog) {
    const ofProvider = column.filter(
      (entry): entry is ProviderEntry => entry.kind === "provider" && entry.provider === provider.provider,
    );
    const entry =
      ofProvider.find((candidate) => candidate.key === open) ??
      ofProvider.find((candidate) => candidate.key === chosen) ??
      ofProvider[0];
    if (entry === undefined) continue;
    for (const row of modelRows(provider, entry, input, true)) {
      if (row.kind === "model" && matches(query, row.name, row.model.id, provider.name)) rows.push(row);
    }
  }
  return rows;
}

// ───────────────────────── which kind of account ─────────────────────────

export const SUBSCRIPTION = "Subscription";
export const API_KEY_WORDS = "API key · paid per use";
/** The trigger's mark of a thread on an API key, and the end of its tooltip. */
export const API_MARK = "API";
export const PAID_PER_USE = "Paid per use with your API key";

/**
 * The kind of the accounts an entry stands for: one account's, or all of a
 * provider's when they are of one kind; `null` when they are mixed or none
 * is known (another computer that does not say).
 */
export function kindOf(accounts: readonly Account[]): Account["kind"] | null {
  const kinds = new Set(accounts.map((account) => account.kind));
  const [only] = [...kinds];
  return kinds.size === 1 && (only === "subscription" || only === "api_key") ? only : null;
}

/** An account's label is worth saying: it is not just the provider's name (or id) again. */
function saysMore(label: string, entry: ProviderEntry): boolean {
  const words = label.trim().toLowerCase();
  return words !== "" && words !== entry.name.trim().toLowerCase() && words !== entry.provider.toLowerCase();
}

/** The line over the list (the twin of the effort column's header): what the open entry is, and its kind of account. */
export interface ListHeader {
  /** The provider's name, or "Model Profiles". */
  title: string;
  /** Muted at the right: the kind and the account; `null`: nothing. */
  detail: string | null;
}

/**
 * The header over the list for the open entry: the provider and, muted,
 * whether it is a subscription (and which one) or an API key, or that Octet
 * picks among several accounts. None while searching: the rows say their
 * provider themselves.
 */
export function listHeader(input: Pick<PickerInput, "accounts">, column: readonly ColumnEntry[], key: string, searching: boolean): ListHeader | null {
  if (searching) return null;
  if (key === PROFILES_KEY) return { title: PROFILES_LABEL, detail: null };
  const entry = column.find((candidate): candidate is ProviderEntry => candidate.kind === "provider" && candidate.key === key);
  if (entry === undefined) return null;
  // (A program that is not signed in: its notice says so.)
  if (entry.signedOut) return { title: entry.name, detail: null };
  const mine = input.accounts.filter((account) => account.provider === entry.provider);
  if (entry.account === null && mine.length > 1) return { title: entry.name, detail: AUTOMATIC_ABOUT };
  const accounts = entry.account !== null ? mine.filter((account) => account.id === entry.account) : mine;
  const kind = kindOf(accounts);
  if (kind === "api_key") return { title: entry.name, detail: API_KEY_WORDS };
  if (kind === null) return { title: entry.name, detail: null };
  const one = accounts.length === 1 ? accounts[0]! : null;
  return {
    title: entry.name,
    detail: one !== null && saysMore(one.label, entry) ?`${SUBSCRIPTION} · ${one.label.trim()}` : SUBSCRIPTION,
  };
}

/** What the list says when it has no rows. */
export function emptyWords(key: string, searching: boolean, machine: string | null, signedOut = false): string {
  if (searching) return NO_MODELS;
  // (A program that is not signed in has its notice instead.)
  if (signedOut) return "";
  if (key === PROFILES_KEY) return NO_PROFILES;
  return machine === null ? NO_MODELS : "No account is connected on that computer yet. Sign in there first.";
}

/** A notice under the list, with what its button does. */
export interface PickerNotice {
  text: string;
  action:
    | { kind: "sign_in"; provider: string; label: string }
    | { kind: "install"; provider: string; label: string }
    | { kind: "settings"; label: string }
    | null;
}

/**
 * The notices under the list (T3 Code's provider status): a program that is
 * not signed in offers to set it up there; an account out of usage says so;
 * a thread on a profile says it moves between its accounts by itself.
 */
export function pickerNotices(input: PickerInput, column: readonly ColumnEntry[], key: string): PickerNotice[] {
  if (key === PROFILES_KEY) {
    return input.profile !== null ? [{ text: `This thread follows “${input.profile}”. ${PROFILE_MOVES}`, action: null }] : [];
  }
  const entry = column.find((candidate): candidate is ProviderEntry => candidate.kind === "provider" && candidate.key === key);
  if (entry === undefined) return [];
  const notices: PickerNotice[] = [];
  const where = input.machine === null ? null : (input.machineName?.trim() || "that computer");
  const canInstall = input.canInstall ?? input.machine === null;
  const canSignIn = input.canSignIn ?? true;
  if ((input.notInstalled ?? []).includes(entry.provider)) {
    // A thread and a sign-in both need the program (also when an account of it is
    // signed in from before): it is installed first.
    const said = pickerInstallNotice(entry.name, where);
    notices.push({
      text: said.text,
      action: canInstall ? { kind: "install", provider: entry.provider, label: said.label } : null,
    });
  } else if (entry.signedOut) {
    notices.push({
      text: `${entry.name} is not signed in on ${where ?? "this computer"}.`,
      action: canSignIn ? { kind: "sign_in", provider: entry.provider, label: `Set up ${entry.name}` } : null,
    });
  } else if (entry.dimmed) {
    const account = input.accounts.find((candidate) => candidate.id === entry.account) ??
      input.accounts.find((candidate) => candidate.provider === entry.provider);
    const key = account?.kind === "api_key";
    notices.push({
      text: key ? "This key is not used for now." : "This account is not used for now: Octet moves on to another one.",
      // (Settings are this computer's: another computer's accounts are managed there.)
      action: input.machine === null ? { kind: "settings", label: "Open provider setup" } : null,
    });
  }
  if (input.profile !== null) notices.push({ text: `This thread follows “${input.profile}”. ${PROFILE_MOVES}`, action: null });
  return notices;
}

// ───────────────────────── the effort column ─────────────────────────

/** An effort as it is said: "xhigh" is "Extra high". */
export function effortWord(effort: string): string {
  const known: Record<string, string> = { xhigh: "Extra high", max: "Max", minimal: "Minimal" };
  const said = known[effort.toLowerCase()];
  if (said !== undefined) return said;
  const spaced = effort.replace(/[_-]+/gu, " ").trim();
  return spaced.charAt(0).toUpperCase() + spaced.slice(1);
}

export interface EffortColumn {
  /** "Effort", or "Options" for a model with options only. */
  title: string;
  /** The model it is for, at the right of the header. */
  model: string | null;
  efforts: { effort: string; label: string; isDefault: boolean; selected: boolean }[];
  options: (ModelOption & { on: boolean })[];
  /** Said where the model has neither. */
  empty: string | null;
}

/** The effort column, for the model chosen (T3 Code's ComposerModelEffort). */
export function effortColumn(catalog: readonly ProviderCatalog[], kept: Target | null): EffortColumn {
  const target = kept !== null ? asListed(catalog, kept) : null;
  const model =
    target !== null
      ? catalog.find((entry) => entry.provider === target.provider)?.models.find((entry) => entry.id === target.model)
      : undefined;
  if (target === null || model === undefined) {
    return { title: "Effort", model: target !== null ? modelName(catalog, target) : null, efforts: [], options: [], empty: NO_EFFORTS };
  }
  const fallback = defaultEffortFor(model);
  const chosen =
    (target.effort !== null && target.effort !== undefined && model.efforts.includes(target.effort) ? target.effort : null) ??
    fallback;
  return {
    title: model.efforts.length === 0 && model.options.length > 0 ? "Options" : "Effort",
    model: model.name,
    efforts: model.efforts.map((effort) => ({
      effort,
      label: effortWord(effort),
      isDefault: effort === fallback,
      selected: effort === chosen,
    })),
    options: model.options.map((option) => ({ ...option, on: target.options?.[option.key] === true })),
    empty: model.efforts.length === 0 && model.options.length === 0 ? NO_EFFORTS : null,
  };
}

/** Move to a model: a new model always starts at its resolved default effort (`medium`), keeping matching options on the same provider. */
export function withModel(provider: string, model: ModelInfo, before: Target | null): Target {
  const sameModel = before?.provider === provider && before?.model === model.id;
  const sameProvider = before?.provider === provider;
  const effort =
    sameModel && before?.effort != null && model.efforts.includes(before.effort)
      ? before.effort
      : defaultEffortFor(model);
  const options: Record<string, unknown> = {};
  if (sameProvider) {
    for (const option of model.options) {
      if (before?.options?.[option.key] === true) options[option.key] = true;
    }
  }
  return { provider, model: model.id, effort: effort ?? null, options };
}

// ───────────────────────── the trigger ─────────────────────────

export interface TriggerWords {
  /** The provider whose mark it shows; `null`: none chosen. */
  provider: string | null;
  providerName: string | null;
  /** The profile's name, in front. */
  profile: string | null;
  /** The model's name (or "Choose model"). */
  model: string;
  /** The effort, muted after the name. */
  effort: string | null;
  /** A "fast" option is on: a bolt after the effort. */
  fast: boolean;
  /** The account's initials on the mark: only for an account chosen among several. */
  badge: string | null;
  /** The thread runs on an API key: a muted "API" after the effort. */
  api: boolean;
  /** Said by a screen reader. */
  label: string;
  /** The tooltip. */
  title: string;
}

/** What the model control in the box's footer says (T3 Code's trigger: mark, name, effort). */
export function triggerWords(
  input: Pick<PickerInput, "catalog" | "accounts" | "target" | "profile" | "account">,
  emptyLabel = "Choose model",
): TriggerWords {
  const { catalog, profile } = input;
  const target = input.target !== null ? asListed(catalog, input.target) : null;
  const provider = target !== null ? catalog.find((entry) => entry.provider === target.provider) : undefined;
  const model =
    target !== null
      ? isProgramsChoice(provider, target.model)
        ? `${provider!.name} ${modelName(catalog, target).toLowerCase()}`
        : modelName(catalog, target)
      : profile !== null
        ? ""
        : emptyLabel;
  const known = provider?.models.find((entry) => entry.id === target?.model);
  const effortValue = target?.effort ?? defaultEffortFor(known);
  const effort = effortValue !== null && (known === undefined || known.efforts.length > 0) ? effortWord(effortValue) : null;
  const fast = target !== null && Object.entries(target.options ?? {}).some(([key, on]) => on === true && key.toLowerCase().includes("fast"));
  const mine = target !== null ? input.accounts.filter((entry) => entry.provider === target.provider) : [];
  const account = profile === null && mine.length > 1 ? mine.find((entry) => entry.id === input.account) : undefined;
  const parts = [profile, model === "" ? null : model, effort, fast ? "Fast" : null].filter(
    (part): part is string => part !== null && part !== "",
  );
  // The kind of account it runs on: the thread's own, else the provider's only one, else all of
  // the provider's when they are of one kind. (A thread on a profile moves between accounts.)
  const chosen = mine.find((entry) => entry.id === input.account);
  const kind = profile !== null || target === null ? null : kindOf(chosen !== undefined ? [chosen] : mine);
  const api = kind === "api_key";
  const label = (api ? [...parts, API_MARK] : parts).join(", ");
  const titleParts = [...parts];
  if (account !== undefined) titleParts.push(account.label);
  else if (profile === null && mine.length > 1) titleParts.push(AUTOMATIC);
  if (kind !== null) titleParts.push(api ? PAID_PER_USE : SUBSCRIPTION);
  return {
    provider: target?.provider ?? null,
    providerName: provider?.name ?? null,
    profile,
    model,
    effort,
    fast,
    badge: account !== undefined ? initials(account.label) : null,
    api,
    label: label === "" ? emptyLabel : label,
    title: profile !== null ? `Model Profile “${profile}” · ${titleParts.slice(1).join(" · ") || "no model yet"}` : titleParts.join(" · "),
  };
}

// ───────────────────────── keys ─────────────────────────

/** Where the keyboard is in the picker. */
export type PickerFocus = "sidebar" | "search" | "list" | "effort";

export type PickerMove =
  | { to: "sidebar" | "search" | "effort" }
  | { pick: true }
  | { highlight: number }
  | { entry: "next" | "previous" }
  | { jump: number }
  | null;

export interface PickerKey {
  key: string;
  shift?: boolean;
  ctrl?: boolean;
  /** The search field is empty. */
  empty?: boolean;
  /** The caret is at the end of the search field. */
  atEnd?: boolean;
}

/**
 * What a key does in the picker, as T3 Code's: from the search field Left
 * (while it is empty) or Shift+Tab goes to the column, Right at the end goes
 * to the effort column, Up and Down move along the list, Enter picks. In the
 * column Right goes back to the search; in the effort column Left does.
 * Anywhere, Ctrl+Shift+Up/Down opens the previous or next entry and Ctrl+1…9
 * picks that row.
 */
export function pickerMove(focus: PickerFocus, event: PickerKey, highlighted: number, rows: number): PickerMove {
  const { key } = event;
  if (event.ctrl && event.shift && (key === "ArrowUp" || key === "ArrowDown")) {
    return { entry: key === "ArrowDown" ? "next" : "previous" };
  }
  if (event.ctrl && !event.shift && /^[1-9]$/u.test(key)) {
    const index = Number(key) - 1;
    return index < rows ? { jump: index } : null;
  }
  if (event.ctrl) return null;
  switch (focus) {
    case "search":
    case "list":
      if (key === "Tab" && event.shift) return { to: "sidebar" };
      if (key === "ArrowLeft" && event.empty === true) return { to: "sidebar" };
      if (key === "ArrowRight" && event.atEnd === true) return { to: "effort" };
      if (key === "ArrowDown" && rows > 0) return { highlight: highlighted < 0 ? 0 : (highlighted + 1) % rows };
      if (key === "ArrowUp" && rows > 0) return { highlight: highlighted <= 0 ? rows - 1 : highlighted - 1 };
      if (key === "Home" && rows > 0 && event.empty === true) return { highlight: 0 };
      if (key === "End" && rows > 0 && event.empty === true) return { highlight: rows - 1 };
      if (key === "Enter" && highlighted >= 0 && highlighted < rows) return { pick: true };
      return null;
    case "sidebar":
      if (key === "ArrowRight" || (key === "Tab" && !event.shift)) return { to: "search" };
      if (key === "ArrowDown") return { entry: "next" };
      if (key === "ArrowUp") return { entry: "previous" };
      return null;
    case "effort":
      if (key === "ArrowLeft" || (key === "Tab" && event.shift)) return { to: "search" };
      return null;
  }
}

/** The entry after (or before) one in the column, skipping none and going round. */
export function nextEntry(column: readonly ColumnEntry[], key: string, way: "next" | "previous"): string {
  const index = column.findIndex((entry) => entry.key === key);
  if (column.length === 0) return key;
  const step = way === "next" ? 1 : -1;
  const at = index < 0 ? 0 : (index + step + column.length) % column.length;
  return column[at]!.key;
}
