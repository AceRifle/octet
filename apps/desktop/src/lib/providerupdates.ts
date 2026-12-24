// The AI programs' versions, and updating them from the app (`octet-core`:
// capability `provider_updates`, `Request::ProviderVersions`,
// `Request::ProviderUpdate`, `Settings::provider_updates`). The engine reads
// each program's version, looks every so often for the newest one its maker
// has out (while the switch is on), and updates it with the command that fits
// how it is installed, once nothing of that program is in use. At the computer
// itself (Settings → Accounts), and, with `provider_install` there, for another
// computer of Connect (Settings → Connect → Computers) from a device that may
// act there; a phone's own Accounts shows nothing of this.
//
// Settings → Accounts shows the version under each program's name and, when a
// newer one is out and Octet knows how to update this install, a button. When
// the window opens and an update is known, one quiet notice says so, once per
// version (T3 Code's rule); its "Update" opens Settings → Accounts at that program.

import type { RunKind } from "./providerinstall";
import type { ProviderUpdateProgress, ProviderVersion, Settings } from "./types";

/** The capability of an engine that knows the programs' versions. */
export const PROVIDER_UPDATES = "provider_updates";

export const PROVIDER_UPDATES_TITLE = "Look for new versions of the AI programs";

export const PROVIDER_UPDATES_ABOUT =
  "Octet looks for new versions of the AI programs you use. It asks each maker's own page now and then, and never updates a program unless you press its Update button. On this computer only.";

export const AUTO_UPDATE_PROVIDERS_TITLE = "Update AI programs automatically after 24 hours";

export const AUTO_UPDATE_PROVIDERS_ABOUT =
  "Automatically update Claude Code and Codex once a new release has been out for 24 hours and no threads are using it.";

/** Where the versions whose notice was shown are kept (`provider@version`). */
export const NOTICED_KEY = "octet.providerUpdatesNoticed";

/** How many lines of an update's output are kept for its panel. */
export const UPDATE_LINES_KEPT = 200;

/** Whether the switch is on: an engine from before it, or a setting it never wrote, counts as on. */
export function providerUpdatesOn(settings: Pick<Settings, "provider_updates"> | null): boolean {
  return settings?.provider_updates !== false;
}

/** Whether automatic provider updates after a 24-hour soak are enabled (strictly opt-in). */
export function autoUpdateProvidersOn(settings: Pick<Settings, "auto_update_providers"> | null): boolean {
  return settings?.auto_update_providers === true;
}

/**
 * Whether version `a` is newer than `b`, number by number (`2.1.400` is newer
 * than `2.1.99`); text after the numbers (`-beta`) counts as older than none.
 * The same rule as `octet_core::proto::newer_version`.
 */
export function newerVersion(a: string, b: string): boolean {
  const parts = (version: string): { numbers: number[]; tail: boolean } | null => {
    const plain = version.trim().replace(/^[vV]+/, "");
    const at = plain.search(/[^0-9.]/);
    const numbers = (at === -1 ? plain : plain.slice(0, at)).split(".").filter((part) => part !== "");
    if (numbers.length === 0 || numbers.some((part) => !/^\d+$/.test(part))) return null;
    return { numbers: numbers.map(Number), tail: at !== -1 };
  };
  const x = parts(a);
  const y = parts(b);
  if (x === null || y === null) return false;
  for (let at = 0; at < Math.max(x.numbers.length, y.numbers.length); at++) {
    const left = x.numbers[at] ?? 0;
    const right = y.numbers[at] ?? 0;
    if (left !== right) return left > right;
  }
  return !x.tail && y.tail;
}

/** The muted line under a program's name ("Claude Code 2.1.326"); `null` while its version is not known. */
export function versionLine(name: string, version: ProviderVersion | undefined): string | null {
  const installed = version?.installed ?? null;
  return installed === null || installed === "" ? null : `${name} ${installed}`;
}

/** Whether a newer version is out than the one installed. */
export function behind(version: ProviderVersion | undefined): boolean {
  const installed = version?.installed ?? null;
  const newest = version?.newest ?? null;
  return installed !== null && newest !== null && newerVersion(newest, installed);
}

/** Whether the Update button is offered: a newer version is out, and Octet knows how to update this install. */
export function updatable(version: ProviderVersion | undefined): boolean {
  return behind(version) && (version?.update ?? null) !== null;
}

/** The button's words ("Update to 2.1.400"). */
export function updateLabel(version: ProviderVersion): string {
  return `Update to ${version.newest ?? ""}`;
}

/** The question's line when idle threads of the program are put to rest before the update. */
export const RESTED_FIRST = "Threads that are idle are put to rest first and wake on your next message.";

/**
 * What the one question before an update says; `rest` only when idle threads
 * will be put to rest. `computer`: another computer of Connect whose program
 * it is (the title names it); left out or `null`, the one the page shows.
 */
export function updateQuestion(name: string, version: ProviderVersion, computer: string | null = null): { title: string; text: string; rest: string | null } {
  const there = (computer ?? "").trim();
  return {
    title: there === "" ? `Update ${name}?` : `Update ${name} on ${there}?`,
    text: `This runs: ${version.update?.command ?? ""}`,
    rest: (version.idle_threads ?? 0) > 0 ? RESTED_FIRST : null,
  };
}

/** The key a version's notice is remembered by. */
export function noticeKey(version: ProviderVersion): string {
  return `${version.provider}@${version.newest ?? ""}`;
}

/**
 * The program the notice is about, if one is due: the switch is on, a newer
 * version is out, Octet can update it, and its notice was not shown before
 * (`noticed`). The first such program in the order given.
 */
export function noticeDue(
  versions: readonly ProviderVersion[],
  noticed: readonly string[],
  settings: Pick<Settings, "provider_updates"> | null,
): ProviderVersion | null {
  if (!providerUpdatesOn(settings)) return null;
  return versions.find((version) => updatable(version) && !noticed.includes(noticeKey(version))) ?? null;
}

/** What the notice says. */
export function noticeText(name: string, version: ProviderVersion): { title: string; text: string } {
  return { title: `${name} ${version.newest ?? ""} is out`, text: `You have ${version.installed ?? ""}.` };
}

/** An update as its panel shows it: what it printed, and once it ended, how. */
export interface UpdateRun {
  lines: readonly string[];
  /** `null` while it runs. */
  end: { ok: boolean; text: string } | null;
  /** An install (`provider_install`) rather than an update; missing: an update. */
  kind?: RunKind;
}

/** An update that was just asked for. */
export const UPDATE_STARTED: UpdateRun = { lines: [], end: null };

/** An update with what the engine told of it added (the last `UPDATE_LINES_KEPT` lines are kept). */
export function withProgress(run: UpdateRun | undefined, progress: ProviderUpdateProgress): UpdateRun {
  const lines = [...(run?.lines ?? []), ...(progress.lines ?? [])].slice(-UPDATE_LINES_KEPT);
  const end = progress.end === undefined ? (run?.end ?? null) : { ok: progress.end.ok === true, text: progress.end.text ?? "" };
  return run?.kind === undefined ? { lines, end } : { lines, end, kind: run.kind };
}

/** The versions in the order the providers are listed (`order`: their ids), the others after them. */
export function inOrder(versions: Readonly<Record<string, ProviderVersion>>, order: readonly string[]): ProviderVersion[] {
  const rank = (id: string) => {
    const at = order.indexOf(id);
    return at === -1 ? order.length : at;
  };
  return Object.values(versions).sort((a, b) => rank(a.provider) - rank(b.provider));
}
