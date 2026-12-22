// The subscriptions of the user's computers, side by side: what each one is
// signed in to, what it lacks that the others have, and the card that offers
// to set a computer up like the others. Each computer signs in itself, on the
// service's own page: nothing of a sign-in ever goes from one computer to
// another, and nothing here says otherwise. Kept apart from the screens so it
// can be tested.

import { awayKind, type MachineState } from "./machines";
import { onPhone } from "./phone";
import type { Account, AccountElsewhere, ConnectInfo, ProviderInfo } from "./types";

type Programs = readonly Pick<ProviderInfo, "id" | "name">[];

/** A program's name, as people know it. */
export function programName(provider: string, programs: Programs): string {
  return programs.find((entry) => entry.id === provider)?.name ?? provider;
}

/**
 * A subscription in a few words: "Claude Code (Work)". The label alone when
 * it names the program already ("Server (Codex)"), the program alone when it
 * has no label of its own.
 */
export function subscriptionWords(provider: string, label: string, programs: Programs): string {
  const program = programName(provider, programs);
  const own = label.trim();
  if (own === "" || own.toLowerCase() === program.toLowerCase()) return program;
  if (own.toLowerCase().includes(program.toLowerCase())) return own;
  return `${program} (${own})`;
}

/** What a computer is signed in to, in one line: "Signed in to: Claude Code (Work), Codex". API keys are not named: they are shared. */
export function signedInWords(accounts: readonly Account[], programs: Programs): string {
  const mine = accounts.filter((account) => account.kind === "subscription");
  if (mine.length === 0) return "Not signed in to any subscription yet.";
  return `Signed in to: ${mine.map((account) => subscriptionWords(account.provider, account.label, programs)).join(", ")}`;
}

/** Over what another computer lacks. */
export const missingLead = (name: string) => `Not signed in on ${name}:`;

/** Over what this computer lacks (Settings → Accounts). */
export const HERE_LEAD = "On your other computers, and not on this one:";

/** Names in a row: "Laptop", "Laptop and Server", "Laptop, Server and Workshop". */
export function namesWords(names: readonly string[]): string {
  if (names.length <= 1) return names[0] ?? "";
  return `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
}

/** Where a subscription is signed in already: "signed in on Laptop". `nameOf`: a device id's name. */
export function whereWords(entry: Pick<AccountElsewhere, "devices">, nameOf: (device: string) => string): string {
  const names = entry.devices.map(nameOf);
  return names.length === 0 ? "signed in on another of your computers" : `signed in on ${namesWords(names)}`;
}

/** Who it is signed in as there, when that is known. */
export function asWhom(entry: Pick<AccountElsewhere, "identity">): string | null {
  const who = entry.identity.trim();
  return who === "" ? null : `as ${who}`;
}

/** Said once in the sign-in dialog for another computer. */
export const signsItself = (machine: string, program: string) =>
  onPhone()
    ? `${machine} signs in itself, on ${program}'s own page. Nothing of a sign-in on your other computers is copied.`
    : `${machine} signs in itself, on ${program}'s own page. Nothing of your sign-in on this computer is copied.`;

/** The title of the sign-in dialog. */
export const signInTitle = (program: string, machine: string | null) =>
  machine === null ? `Sign in to ${program}` : `Sign ${machine} in to ${program}`;

/** Said when a sign-in has gone through. */
export function signedInNow(program: string, label: string, machine: string | null): string {
  return machine === null ? `Connected ${program} account "${label}".` : `${machine} is signed in to ${program} now ("${label}").`;
}

/** Said when an account was signed in again. */
export function signedInAgain(program: string, label: string, machine: string | null): string {
  return machine === null ? `Signed in again: ${program} account "${label}".` : `${machine} is signed in to ${program} again ("${label}").`;
}

/** Said when the other computer cannot be signed in from here, because its Octet is older. */
export const signInNeedsNewer = (machine: string) =>
  `Octet on ${machine} needs an update before it can be signed in from here. Until then, sign in there itself.`;

/** Said when the line to the other computer was lost in the middle of a sign-in. */
export const signInLineLost = (machine: string) =>
  `The connection to ${machine} was lost during the sign-in. Try again once it is back.`;

/** A device that may only look sees what is missing, and no buttons. */
export const lookOnlySignIn = (machine: string) => `This device may only look at ${machine}, so it cannot sign it in from here.`;

// ───────────────────────── "Set up ‹Server› like your other computers" ─────────────────────────

export const setUpTitle = (machine: string) => `Set up ${machine} like your other computers`;
export const setUpLead = (machine: string) =>
  `These subscriptions are signed in on your other computers and not on ${machine}. Each needs one sign-in there, on the service's own page.`;
export const API_KEYS_ARRIVE = "API keys need nothing: they arrive by themselves.";

/** Whether a computer answers itself right now (not through Connect's copy): only then is it asked what it lacks. */
export function answersItself(machine: Pick<MachineState, "name" | "reach" | "online" | "why" | "reading" | "closed" | "stopped">): boolean {
  return awayKind(machine) === null && machine.reading === "machine";
}

/**
 * The other computers whose "Set up … like your other computers" card is
 * shown: on, answering themselves, lacking something, and not closed by the
 * person in this window (`closed`: their ids).
 */
export function setUpWanted(machines: Readonly<Record<string, MachineState>>, closed: readonly string[]): MachineState[] {
  return Object.values(machines).filter(
    (machine) => answersItself(machine) && (machine.elsewhere?.length ?? 0) > 0 && !closed.includes(machine.id),
  );
}

/** Whether Sign in is offered for another computer: never to a device that may only look. */
export function maySignInThere(rights: ConnectInfo["rights"]): boolean {
  return rights !== "look";
}
