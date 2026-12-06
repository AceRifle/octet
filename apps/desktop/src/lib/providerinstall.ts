// Installing an AI program that is not on a computer yet (capability
// `provider_install`). The engine lists such a program with its versions
// (`provider_versions`): `installed` is null, and either `install` (Claude
// Code, Codex and Antigravity: the maker's own installer, which Octet fetches and runs
// after one question) or `page` (the others: the maker's page, opened in the
// person's own browser). The install is reported as an update is
// (`provider_update`: its lines and its end), so the same panel shows both.
//
// What is worked out here without a screen: the row's state, the question's
// sentences, the panel's words and the model picker's notice.

import type { ProviderInstallWay, ProviderVersion } from "./types";
import type { UpdateRun } from "./providerupdates";

/** The capability of an engine that lists programs that are not installed, and installs Claude Code and Codex (Antigravity too, where the engine gives its installer). */
export const PROVIDER_INSTALL = "provider_install";

/** The quiet words in the place of a version line. */
export const NOT_INSTALLED = "Not installed";
/** The button that asks the question. */
export const INSTALL = "Install";
/** The link to the maker's page of a program Octet does not install. */
export const HOW_TO_INSTALL = "How to install";
/** The picker's action for a program that is not installed. */
export const INSTALL_ELLIPSIS = "Install…";
/** The panel's button after a failure. */
export const TRY_AGAIN = "Try again";
/** The panel's button while it runs. */
export const STOP = "Stop";

/** How the panel shows a run: an update, or an install. */
export type RunKind = "update" | "install";

/** An install that was just asked for (the panel shows it at once). */
export const INSTALL_STARTED: UpdateRun = { lines: [], end: null, kind: "install" };

/** Whether the engine says this program is not installed (with a way to install it or its maker's page). */
export function notInstalled(version: ProviderVersion | undefined): boolean {
  if (version === undefined) return false;
  const installed = version.installed ?? null;
  return (installed === null || installed === "") && ((version.install ?? null) !== null || (version.page ?? null) !== null);
}

/** What a program's row shows in the place of its version line. */
export type InstallRow =
  /** Installed, or nothing known: the row is as it was. */
  | { kind: "none" }
  /** Not installed, and Octet can install it: "Not installed" and Install (in the place of Sign in). */
  | { kind: "install"; way: ProviderInstallWay; running: boolean }
  /** Not installed, and Octet cannot: "Not installed" and the maker's page. */
  | { kind: "page"; page: string };

/**
 * What a program's row shows. `run`: its install's (or update's) panel, while
 * there is one; an install that runs keeps the row as "not installed" until
 * the engine says the version.
 */
export function installRow(version: ProviderVersion | undefined, run: UpdateRun | undefined): InstallRow {
  if (version === undefined || !notInstalled(version)) return { kind: "none" };
  const way = version.install ?? null;
  if (way !== null) return { kind: "install", way, running: version.busy === true || (run !== undefined && run.end === null) };
  return { kind: "page", page: version.page ?? "" };
}

/** Whose installer each program's is (the question names the maker); another program: its own name. */
export function makerOf(provider: string, name: string): string {
  if (provider === "claude") return "Anthropic";
  if (provider === "codex") return "OpenAI";
  if (provider === "antigravity") return "Google";
  return name;
}

/** "this computer", or the computer's name when the page shows another one (a phone's stand-in, a computer of Connect). */
export function whereWords(computer: string | null): string {
  return computer === null || computer.trim() === "" ? "this computer" : computer;
}

/** What the one question before an install says. */
export interface InstallQuestion {
  title: string;
  /** The maker's line, as the engine gives it (shown in monospace). */
  command: string;
  from: string;
  lands: string;
  /** What else it changes; `null` when the engine says nothing. */
  changes: string | null;
}

/** The question: `Install Codex on Server?`, the maker's command, where it comes from and where it lands. */
export function installQuestion(provider: string, name: string, way: ProviderInstallWay, computer: string | null): InstallQuestion {
  const changes = (way.changes ?? "").trim();
  return {
    title: `Install ${name} on ${whereWords(computer)}?`,
    command: way.command,
    from: `It is ${makerOf(provider, name)}'s own installer, fetched from ${way.from}.`,
    lands: `It lands in ${way.lands} and needs no administrator rights.`,
    changes: changes === "" ? null : changes,
  };
}

/** The panel's sentence while a run goes on. */
export function runningWords(kind: RunKind | undefined, name: string): string {
  return kind === "install" ? `Installing ${name}…` : `Updating ${name}…`;
}

/** What the panel's log is called for a screen reader. */
export function logLabel(kind: RunKind | undefined, name: string): string {
  return kind === "install" ? `What installing ${name} printed` : `What updating ${name} printed`;
}

/** Whether the panel offers Try again: an install that ended without working. */
export function offersTryAgain(run: UpdateRun | undefined): boolean {
  return run !== undefined && run.kind === "install" && run.end !== null && !run.end.ok;
}

/** Whether the panel offers Stop: an install that runs. */
export function offersStop(run: UpdateRun | undefined): boolean {
  return run !== undefined && run.kind === "install" && run.end === null;
}

/** The model picker's notice for a program that is not installed on a computer, and its action. */
export function pickerInstallNotice(name: string, computer: string | null = null): { text: string; label: string } {
  return { text: `${name} is not installed on ${whereWords(computer)}.`, label: INSTALL_ELLIPSIS };
}

/** The programs that are not installed, by id, as the picker is told them. */
export function notInstalledIds(versions: Readonly<Record<string, ProviderVersion>>): string[] {
  return Object.values(versions)
    .filter((version) => notInstalled(version))
    .map((version) => version.provider);
}

// ───────────────────────── the question, after the yes ─────────────────────────

/**
 * While the engine fetches and checks the installer (it answers once the
 * script runs, up to a minute later): the question says what it waits for,
 * and offers only Stop.
 */
export function fetchingWords(provider: string, name: string, way: ProviderInstallWay): string {
  return `Fetching ${makerOf(provider, name)}'s installer from ${way.from}…`;
}

/** What the engine answers when a stop came while the installer was still being fetched: nothing to say. */
export const STOPPED_WHILE_FETCHING = "The install was stopped.";

/**
 * What the question does with the engine's answer to the yes: `null` (it
 * runs: the question closes and the panel shows it), or the refusal's one
 * sentence, said quietly where the question was (with Try again). A stop the
 * person asked for while it was fetched closes the question without a word.
 */
export function afterYes(refusal: string | null, stopped: boolean): { close: boolean; said: string | null } {
  if (refusal === null) return { close: true, said: null };
  if (stopped || refusal.trim() === STOPPED_WHILE_FETCHING) return { close: true, said: null };
  return { close: false, said: refusal.trim() };
}

// ───────────────────────── a sign-in for a program that is not there ─────────────────────────

/**
 * What a sign-in started for a program finds on the computer it is for: `null`
 * (it is there, or nothing is known: sign in as before), or the row of a
 * program that is not installed, which is offered instead.
 */
export function missingForSignIn(version: ProviderVersion | undefined): Exclude<InstallRow, { kind: "none" }> | null {
  const row = installRow(version, undefined);
  return row.kind === "none" ? null : row;
}

/** What the question says above itself when a sign-in brought it (the program is missing), and its title for a maker's page. */
export function missingWords(name: string, computer: string | null, row: Exclude<InstallRow, { kind: "none" }>): { title: string | null; lead: string } {
  const where = whereWords(computer);
  if (row.kind === "install") {
    return { title: null, lead: `${name} is not installed on ${where}, and signing in needs it. Install it first, then sign in.` };
  }
  return {
    title: `${name} is not installed on ${where}`,
    lead: `Signing in needs it. Octet does not install ${name} itself: its maker's page says how.`,
  };
}

// ───────────────────────── another computer's programs ─────────────────────────

/** One of another computer's programs as Settings → Connect lists it. */
export type ProgramThereRow =
  /** Not installed there, and Octet can install it: "Not installed" and Install. */
  | { kind: "install"; id: string; name: string }
  /** Installed there: its version, and "Update to …" when a newer one is out and Octet knows how. */
  | { kind: "version"; id: string; name: string; installed: string };

/**
 * Another computer's programs, in the order given: the ones that are installed
 * (with their version) and the ones Octet can install there; a program whose
 * panel is open stays listed until it is closed. The maker's-page ones and the
 * ones whose version is unknown are left out (nothing can be done there from here).
 */
export function programsThereRows(
  programs: readonly { id: string; name: string }[],
  versions: Readonly<Record<string, ProviderVersion>>,
  runs: Readonly<Record<string, UpdateRun>>,
): ProgramThereRow[] {
  const rows: ProgramThereRow[] = [];
  for (const program of programs) {
    const version = versions[program.id];
    const installed = (version?.installed ?? "").trim();
    if (installed !== "") rows.push({ kind: "version", id: program.id, name: program.name, installed });
    else if ((version?.install ?? null) !== null || runs[program.id] !== undefined) rows.push({ kind: "install", id: program.id, name: program.name });
  }
  return rows;
}

/** What the search of Settings says of a program that is not installed (found by "install"). */
export function searchDetail(version: ProviderVersion): string {
  return (version.install ?? null) !== null ? `${NOT_INSTALLED}. ${INSTALL} it from here.` : `${NOT_INSTALLED}. ${HOW_TO_INSTALL}.`;
}
