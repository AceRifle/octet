// The usage card over the thread list, and the age and "Check now" of
// Settings → Usage and the account cards (capability `usage_check`), as it
// is worked out without a page: what the card lists and in which order, the
// words for a reading's age, whether opening the card asks afresh, and which
// limits have reset since they were read.

import { ago, isStale, spendSummary } from "./format";
import type { Account, ProviderCatalog } from "./types";

/** The engine can ask an AI program for an account's limits without a thread. */
export const USAGE_CHECK = "usage_check";

/** Opening the card asks afresh when a reading that can be renewed is older than this (or missing). */
export const ASK_AFTER_MS = 5 * 60 * 1000;

export const CARD_TITLE = "Usage";
export const CHECK_NOW = "Check now";
export const NO_READING = "No reading yet";
export const SIGNED_OUT = "Signed out.";
export const SIGN_IN_AGAIN = "Sign in again";
export const PAID_PER_USE = "Paid per use";
export const ALL_USAGE = "All usage";

/** What is said under an account whose last check got no reading. `program`: the program's name. */
export function noAnswerWords(account: Account, program: string): string {
  return account.kind === "api_key"
    ? "No answer from the service just now."
    : `No answer from ${program} just now. If this keeps happening, sign in again.`;
}

/** True when the last check got no reading for this account and no stronger notice is shown. */
export function checkFailed(account: Account): boolean {
  return account.usage_check_failed === true && account.signed_out !== true && !account.paused;
}

/** "checked 5m ago", "checked just now". */
export function ageWords(when: string, now = Date.now()): string {
  return `checked ${ago(when, now)}`;
}

/** When the oldest of these accounts' readings was taken; `null` when none has one. */
export function oldestReading(accounts: readonly Account[]): string | null {
  let oldest: string | null = null;
  for (const account of accounts) {
    const at = account.usage_checked_at;
    if (at === undefined || at === null || Number.isNaN(Date.parse(at))) continue;
    if (oldest === null || Date.parse(at) < Date.parse(oldest)) oldest = at;
  }
  return oldest;
}

/** The age words of the oldest reading among these accounts; `null` (nothing is said) without one. */
export function oldestAge(accounts: readonly Account[], now = Date.now()): string | null {
  const oldest = oldestReading(accounts);
  return oldest === null ? null : ageWords(oldest, now);
}

/**
 * Whether a check without a thread asks for this account, so that its
 * "Check now" is offered: the engine says it can (`usage_check`: a Claude
 * Code or Codex subscription, or an Antigravity one whose program has its
 * status line) and it is not set aside (the engine skips a paused account
 * and answers with it as it was).
 */
export function canAsk(account: Account): boolean {
  return account.usage_check === true && !account.paused;
}

/** The accounts a check without a thread asks for. */
export function askable(accounts: readonly Account[]): Account[] {
  return accounts.filter(canAsk);
}

/**
 * Whether opening the card asks afresh: the oldest reading among the accounts
 * that can be asked is missing or older than five minutes. None can be asked:
 * never (asking would change nothing).
 */
export function opensAsking(accounts: readonly Account[], now = Date.now()): boolean {
  return askable(accounts).some((account) => {
    const at = account.usage_checked_at;
    if (at === undefined || at === null) return true;
    const read = Date.parse(at);
    return Number.isNaN(read) || now - read > ASK_AFTER_MS;
  });
}

/** A limit whose reset time has passed (lib/format.ts, where the few-words summary uses it too). */
export { isStale };

/**
 * The accounts whose readings make the age of a list's header: those a check
 * can ask for (so "Check now" renews the age); none can be asked, every one.
 * An account card's own age stays that account's.
 */
export function headerAgeAccounts(accounts: readonly Account[]): readonly Account[] {
  const asked = askable(accounts);
  return asked.length > 0 ? asked : accounts;
}

/** The age words in the header of the card and of Settings → Usage; `null` (nothing is said) without a reading. */
export function headerAge(accounts: readonly Account[], now = Date.now()): string | null {
  return oldestAge(headerAgeAccounts(accounts), now);
}

const resetTimeFormatter = new Intl.DateTimeFormat(undefined, {
  weekday: "short",
  day: "numeric",
  month: "short",
  hour: "2-digit",
  minute: "2-digit",
});

/** The tooltip of a limit's row: the exact time it resets. */
export function resetTooltip(resetsAt: string): string {
  const at = new Date(resetsAt);
  if (Number.isNaN(at.getTime())) return "";
  const when = resetTimeFormatter.format(at);
  return `Resets ${when}`;
}

/** What the card says under an account. */
export type CardBody = "limits" | "plan" | "no-reading" | "paid-per-use";

/** One account in the card; `label` only when its program has several. */
export interface CardAccount {
  account: Account;
  label: string | null;
  body: CardBody;
}

/** One AI program in the card, with its accounts. */
export interface CardProgram {
  provider: string;
  name: string;
  accounts: CardAccount[];
}

/**
 * What is said under one account: its limits; without any, "Paid per use"
 * for a key, the name of its plan when its program named one (Antigravity's
 * "Google AI Pro"), else "No reading yet".
 */
export function cardBody(account: Account): CardBody {
  if (account.usage.length > 0 || spendSummary(account.spend) !== null) return "limits";
  if (account.kind === "api_key") return "paid-per-use";
  return planOf(account) === null ? "no-reading" : "plan";
}

/** The name of the account's plan, trimmed; `null` when it has none. */
export function planOf(account: Account): string | null {
  const plan = account.plan?.trim() ?? "";
  return plan === "" ? null : plan;
}

/** The words under an account that has no limits to show. */
export function bodyWords(account: Account, body: CardBody): string {
  if (body === "paid-per-use") return PAID_PER_USE;
  if (body === "plan") return planOf(account) ?? NO_READING;
  return NO_READING;
}

/**
 * What the card lists: each AI program that has an account, in the catalog's
 * order (a program the catalog does not name after those, by name), the
 * subscriptions before the API keys; within a program its accounts in the
 * order the engine keeps them.
 */
export function cardPrograms(accounts: readonly Account[], catalog: readonly ProviderCatalog[]): CardProgram[] {
  const groups = new Map<string, Account[]>();
  for (const account of accounts) groups.set(account.provider, [...(groups.get(account.provider) ?? []), account]);
  const place = (provider: string) => {
    const at = catalog.findIndex((entry) => entry.provider === provider);
    return at < 0 ? catalog.length : at;
  };
  const nameOf = (provider: string) => catalog.find((entry) => entry.provider === provider)?.name ?? provider;
  const onlyKeys = (list: Account[]) => list.every((account) => account.kind === "api_key");
  return [...groups.entries()]
    .sort(
      ([a, listA], [b, listB]) =>
        Number(onlyKeys(listA)) - Number(onlyKeys(listB)) || place(a) - place(b) || nameOf(a).localeCompare(nameOf(b)),
    )
    .map(([provider, list]) => ({
      provider,
      name: nameOf(provider),
      accounts: list.map((account) => ({ account, label: list.length > 1 ? account.label : null, body: cardBody(account) })),
    }));
}
