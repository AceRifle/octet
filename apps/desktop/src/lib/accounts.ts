// How the Accounts screen sorts what there is to connect, and what the form
// for an API key accepts. Kept apart from the screen so it can be tested.

import type { Account, ApiProviderInfo, ProviderCatalog, ProviderInfo } from "./types";

export const UNTRIED_TAG = "Not yet tried with the real program";
/** The short badge that says it (its words, and why, in its tooltip). */
export const UNTRIED_BADGE = "Untried";
export const UNTRIED_ABOUT =
  "Octet speaks this program's standard protocol, but nobody has been able to test it with a real subscription yet. If something does not work, tell us.";

/** A subscription program with the accounts signed in to it. */
export interface SubscriptionEntry {
  provider: ProviderInfo;
  accounts: Account[];
  /** No further sign-in fits: the program has one for the whole computer. */
  full: boolean;
}

export interface SubscriptionGroups {
  /** The programs Octet has been used with for real, in the order given. */
  main: SubscriptionEntry[];
  /** The untried ones, behind "More programs". */
  more: SubscriptionEntry[];
  /** One of the untried programs is in use, so they start out shown. */
  moreInUse: boolean;
}

function isKey(account: Account): boolean {
  return account.kind === "api_key";
}

export function subscriptionGroups(
  providers: readonly ProviderInfo[],
  accounts: readonly Account[],
): SubscriptionGroups {
  const entries = providers.map((provider): SubscriptionEntry => {
    const mine = accounts.filter((account) => account.provider === provider.id && !isKey(account));
    return { provider, accounts: mine, full: !provider.several_accounts && mine.length > 0 };
  });
  const main = entries.filter((entry) => entry.provider.untried !== true);
  const more = entries.filter((entry) => entry.provider.untried === true);
  return { main, more, moreInUse: more.some((entry) => entry.accounts.length > 0) };
}

/** A service with the keys added for it. */
export interface ApiEntry {
  provider: ApiProviderInfo;
  accounts: Account[];
  /** Whether this program can add a key for it. */
  canAdd: boolean;
}

/**
 * The services a key can be added for, in the order given, each with its
 * keys. A key for a service this program does not list (the engine is newer
 * than the program) still gets its place, so it can be renamed or removed.
 */
export function apiGroups(
  providers: readonly ApiProviderInfo[],
  accounts: readonly Account[],
  catalog: readonly ProviderCatalog[] = [],
): ApiEntry[] {
  const keys = accounts.filter(isKey);
  const entries = providers.map(
    (provider): ApiEntry => ({
      provider,
      accounts: keys.filter((account) => account.provider === provider.id),
      canAdd: true,
    }),
  );
  for (const account of keys) {
    if (entries.some((entry) => entry.provider.id === account.provider)) continue;
    const name = catalog.find((listed) => listed.provider === account.provider)?.name ?? account.provider;
    entries.push({
      provider: { id: account.provider, name, needs_base_url: false },
      accounts: keys.filter((other) => other.provider === account.provider),
      canAdd: false,
    });
  }
  return entries;
}

/** Whether a program is one of the untried ones. */
export function isUntried(providers: readonly ProviderInfo[] | undefined, id: string): boolean {
  return providers?.some((provider) => provider.id === id && provider.untried === true) ?? false;
}

export interface KeyForm {
  label: string;
  key: string;
  baseUrl: string;
}

/** What is wrong with the form, as a sentence; `null` when it can be sent. */
export function keyFormProblem(form: KeyForm, needsBaseUrl: boolean): string | null {
  if (form.label.trim() === "") return "Give the key a name.";
  if (form.key.trim() === "") return "Paste the key.";
  if (needsBaseUrl) {
    const address = form.baseUrl.trim();
    if (address === "") return "Enter the service's address.";
    if (!/^https?:\/\/[^\s/]+/i.test(address) || /\s/.test(address)) {
      return "The address has to start with https:// (or http://).";
    }
  }
  return null;
}

/** What is handed to the program: tidied, and no address where none is asked for. */
export function keyFormValues(
  form: KeyForm,
  needsBaseUrl: boolean,
): { label: string; key: string; baseUrl: string | null } {
  return {
    label: form.label.trim(),
    key: form.key.trim(),
    baseUrl: needsBaseUrl ? form.baseUrl.trim() : null,
  };
}

/**
 * Whether a failure means the program around the page is older than this
 * page and does not know the command at all.
 */
export function isUnknownCommand(err: unknown): boolean {
  const text = err instanceof Error ? err.message : String(err);
  // The program's own words for it: "Command open_path not found".
  return /\bcommand [\w:|-]+ not found\b/i.test(text);
}
