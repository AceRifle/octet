// The Codex accounts on this computer share their conversations
// (`octet-core`: capability `codex_shared`, `Settings::codex_shared`,
// `Account::sharing`), so that a thread that moves to another of them carries
// on in the same Codex conversation. Only the conversations are shared, never
// a sign-in. On unless switched off, and it stays with this computer (it is
// not among the settings shared between machines). Switched off, no account
// joins any more; those that joined stay joined.

import type { Account, Settings } from "./types";

/** The capability of an engine that has the switch. */
export const CODEX_SHARED = "codex_shared";

export const CODEX_SHARED_TITLE = "Codex accounts share their conversations";

export const CODEX_SHARED_ABOUT =
  "The Codex accounts you signed in to through Octet on this computer keep their conversations in one place, so a thread that moves to another of them carries on in the same Codex conversation instead of being told a summary. Only the conversations are shared, never a sign-in. Switched off, no other account joins; those that joined stay joined. On this computer only.";

/** Whether the switch is on: an engine from before it, or a setting it never wrote, counts as on. */
export function codexSharedOn(settings: Pick<Settings, "codex_shared"> | null): boolean {
  return settings?.codex_shared !== false;
}

/** What the account list says of a Codex account's conversations; `null` for any other account, or an engine from before. */
export function sharingText(account: Pick<Account, "sharing">): string | null {
  const sharing = account.sharing;
  if (sharing === undefined || sharing === null) return null;
  if (sharing.state === "shared") return "Shares conversations with your other Codex accounts";
  return `Keeps its conversations apart: ${sharing.why}`;
}
