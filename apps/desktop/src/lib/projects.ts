// Getting a project onto another computer (cloning it there, or putting the
// project of this window there), and a project's set-up command for the
// copies threads work in. The words and the rules, kept apart from the
// screens so they can be tested.

import { folderName } from "./format";
import type { FolderList, GithubAccount, GithubRepository, Origin } from "./types";

/** A copy of a folder of this computer to another one, while it is under way (inside `CloneFlow`). */
export interface SendFlow {
  phase: "packing" | "sending" | "unpacking";
  /** The folder of this computer that travels now (whole path). */
  folder: string;
  /** How far the sending is, in bytes (both 0 outside "sending"). */
  sent: number;
  size: number;
  /** The folders that come after this one (whole paths); the project itself is always the last. */
  waiting: readonly string[];
  /** The project all of this is for (whole path). */
  project: string;
}

/** A clone under way in this window, on another computer (or, from GitHub, on this one). */
export interface CloneFlow {
  /** The computer it is cloned on (its id; `null`: this one), and its name. */
  machine: string | null;
  name: string;
  address: string;
  branch: string | null;
  /** The clone's id, once that computer has answered. */
  id: string | null;
  /** The folder it goes into there, once that computer has said. */
  path: string | null;
  /** What git said lately, oldest first. */
  said: readonly string[];
  /** The folder the project is in now, once it is done. */
  done: string | null;
  /** Why it did not work: the sentence it came with. */
  problem: string | null;
  /** Stop was pressed; the end is on its way. */
  stopping: boolean;
  /** When it is done, the folder becomes the next thread's there (nobody else asked for it). */
  forDraft: boolean;
  /** The local folder on this PC being cloned onto another computer (for auto-linking when done). */
  localDir?: string | null;
  /** Present when copying a folder from this computer instead of cloning from an address. */
  send?: SendFlow | null;
}

/** How many of git's lines are shown. */
export const SAID_SHOWN = 6;

/** What git said, with one more line: only the last few are kept. */
export function withSaid(said: readonly string[], text: string): string[] {
  const line = text.trim();
  if (line === "") return [...said];
  // A progress line that only counts on replaces the one before it.
  const head = (entry: string) => entry.replace(/\s*\d+%.*$/, "");
  const last = said[said.length - 1];
  const kept = last !== undefined && /\d+%/.test(last) && head(last) === head(line) ? said.slice(0, -1) : said;
  return [...kept, line].slice(-SAID_SHOWN);
}

/** The branch as typed: nothing typed is the project's own. */
export function branchOf(typed: string): string | null {
  const branch = typed.trim();
  return branch === "" ? null : branch;
}

export const CLONE_TITLE = "Clone from an address…";
export const cloneLead = (machine: string) =>
  `${machine} fetches the project itself, into its projects folder, and the new folder is chosen when it is done.`;

// ───────────────────────── putting this window's project on another computer ─────────────────────────

/** The row that offers it: "Put octet on Server" and where it comes from. */
export function putOnWords(project: string, machine: string, origin: Pick<Origin, "address" | "branch">): { title: string; detail: string } {
  const address = origin.address ?? "";
  const branch = (origin.branch ?? "").trim();
  return {
    title: `Put ${project} on ${machine}`,
    detail: branch === "" ? `from ${address}` : `from ${address}, branch ${branch}`,
  };
}

/** Said before it starts, over what will not be there. */
export const putOnLead = (machine: string) =>
  `${machine} fetches the project from that address, so only what is there arrives. Not there on ${machine}:`;

/** What will not be there, each line only when it is true; the last always is. */
export function leftBehind(origin: Pick<Origin, "unpushed" | "changes">): string[] {
  const lines: string[] = [];
  if (origin.unpushed === true) lines.push("Work you committed and never pushed.");
  if (origin.changes === true) lines.push("Changes you have not committed.");
  lines.push("Files Git does not keep, such as .env.");
  return lines;
}

/** Whether a project can be put on another computer: only one that has an address to fetch it from. */
export function canPutOn(origin: Origin | null | undefined): origin is Origin & { address: string } {
  return typeof origin?.address === "string" && origin.address.trim() !== "";
}

/** Parse a Git remote address (`https://…` or `git@…:…`) into `{ host, owner, name }`, or `null` if not a two-part repo URL. */
export function remoteRepository(address: string | null | undefined): GithubRepository | null {
  const text = (address ?? "").trim();
  if (text === "") return null;
  const https = /^https?:\/\/([^/\s@]+@)?([^/\s:]+)(?::\d+)?\/([^/\s]+)\/([^/\s]+?)(?:\.git)?\/?$/i.exec(text);
  if (https !== null) {
    return { host: https[2]!.toLowerCase(), owner: https[3]!, name: https[4]! };
  }
  const ssh = /^(?:ssh:\/\/)?git@([^:/\s]+)(?::\d+)?[:/]([^/\s]+)\/([^/\s]+?)(?:\.git)?\/?$/i.exec(text);
  if (ssh !== null) {
    return { host: ssh[1]!.toLowerCase(), owner: ssh[2]!, name: ssh[3]! };
  }
  return null;
}

/** All usable GitHub accounts on a computer whose host matches `address`'s remote host. */
export function matchingGithubAccounts(
  address: string | null | undefined,
  accounts: readonly GithubAccount[] | undefined,
): GithubAccount[] {
  const repo = remoteRepository(address);
  if (repo === null) return [];
  const want = repo.host.toLowerCase();
  return (accounts ?? []).filter(
    (account) => account.usable !== false && (account.host.trim() || "github.com").toLowerCase() === want,
  );
}

/** The best usable GitHub account on a computer to clone `address` with, or `null` if none matches. */
export function matchingGithubAccount(
  address: string | null | undefined,
  accounts: readonly GithubAccount[] | undefined,
): GithubAccount | null {
  return matchingGithubAccounts(address, accounts)[0] ?? null;
}

/**
 * The address handed to `project_clone`: when cloning as a GitHub account
 * whose host matches the remote, send `owner/name` so the remote computer
 * authenticates over HTTPS with that account even if the local computer uses
 * SSH (`git@github.com:…`).
 */
export function cloneAddressFor(address: string, account: Pick<GithubAccount, "host"> | null): string {
  const trimmed = address.trim();
  if (account === null) return trimmed;
  const repo = remoteRepository(trimmed);
  if (repo === null) return trimmed;
  const host = (account.host.trim() || "github.com").toLowerCase();
  return repo.host === host ? `${repo.owner}/${repo.name}` : trimmed;
}

/** Map of `normalizeLocalPath(localDir) -> remoteDir` for a remote computer. */
export type RemoteProjectLinks = Readonly<Record<string, string>>;

/**
 * Normalize a local (or remote) path solely for lookup keys: trims whitespace,
 * strips trailing separators (keeping roots like `/` or `c:/`), and folds
 * `\` to `/` and case on Windows paths.
 */
export function normalizeLocalPath(dir: string): string {
  const trimmed = dir.trim();
  if (trimmed === "") return "";
  const windows = /^[a-zA-Z]:/.test(trimmed) || trimmed.includes("\\");
  const slashed = trimmed.replace(/\\/g, "/");
  if (windows) {
    const stripped = slashed.replace(/\/+$/, "");
    if (/^[a-zA-Z]:$/.test(stripped)) return `${stripped.toLowerCase()}/`;
    return stripped.toLowerCase();
  }
  if (/^\/+$/.test(slashed)) return "/";
  return slashed.replace(/\/+$/, "");
}

/** The remembered remote folder linked to `localDir`, or `null` if none. */
export function linkedRemoteDir(localDir: string | null, links: RemoteProjectLinks | null | undefined): string | null {
  if (localDir === null || links == null) return null;
  const key = normalizeLocalPath(localDir);
  if (key === "") return null;
  const target = links[key];
  return typeof target === "string" && target.trim() !== "" ? target : null;
}

/**
 * Find whether a remote computer already has a project matching a local one:
 * first by remembered link, then by matching repository (`host/owner/name`),
 * then by exact folder name when that name is unique among existing projects there.
 */
export function matchingProjectOn<P extends { dir: string; exists?: boolean; repository?: GithubRepository | null }>(
  localDir: string | null,
  localOrigin: Pick<Origin, "address"> | null | undefined,
  localProject: Pick<{ repository?: GithubRepository | null }, "repository"> | null | undefined,
  remoteProjects: readonly P[] | null | undefined,
  links?: RemoteProjectLinks | null,
): P | null {
  if (localDir === null || remoteProjects == null || remoteProjects.length === 0) return null;
  const present = remoteProjects.filter((project) => project.exists !== false);
  const linked = linkedRemoteDir(localDir, links);
  if (linked !== null) {
    const wantKey = normalizeLocalPath(linked);
    const byLink = present.find((project) => normalizeLocalPath(project.dir) === wantKey);
    if (byLink !== undefined) return byLink;
  }
  const localRepo = localProject?.repository ?? remoteRepository(localOrigin?.address);
  if (localRepo !== null) {
    const same = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();
    const wantHost = (localRepo.host || "github.com").toLowerCase();
    const byRepo = present.find(
      (project) =>
        project.repository != null &&
        same(project.repository.owner, localRepo.owner) &&
        same(project.repository.name, localRepo.name) &&
        same(project.repository.host || "github.com", wantHost),
    );
    if (byRepo !== undefined) return byRepo;
  }
  const wantName = folderName(localDir).toLowerCase();
  if (wantName === "") return null;
  const byName = present.filter((project) => folderName(project.dir).toLowerCase() === wantName);
  return byName.length === 1 ? byName[0]! : null;
}

/**
 * Resolve a local project to its remote folder on another computer, including
 * saved links whose remote folder is not yet in `remoteProjects` (as long as it
 * is not explicitly marked `exists === false`).
 */
export function resolveRemoteMatch<P extends { dir: string; exists?: boolean; repository?: GithubRepository | null }>(
  localDir: string | null,
  localOrigin: Pick<Origin, "address"> | null | undefined,
  localProject: Pick<{ repository?: GithubRepository | null }, "repository"> | null | undefined,
  remoteProjects: readonly P[] | null | undefined,
  links?: RemoteProjectLinks | null,
): { dir: string; via: "link" | "repo" | "name" } | null {
  if (localDir === null) return null;
  const linked = linkedRemoteDir(localDir, links);
  if (linked !== null) {
    const wantKey = normalizeLocalPath(linked);
    const listed = (remoteProjects ?? []).find((project) => normalizeLocalPath(project.dir) === wantKey);
    if (listed === undefined) return { dir: linked, via: "link" };
    if (listed.exists !== false) return { dir: listed.dir, via: "link" };
  }
  if (remoteProjects == null || remoteProjects.length === 0) return null;
  const present = remoteProjects.filter((project) => project.exists !== false);
  const localRepo = localProject?.repository ?? remoteRepository(localOrigin?.address);
  if (localRepo !== null) {
    const same = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();
    const wantHost = (localRepo.host || "github.com").toLowerCase();
    const byRepo = present.find(
      (project) =>
        project.repository != null &&
        same(project.repository.owner, localRepo.owner) &&
        same(project.repository.name, localRepo.name) &&
        same(project.repository.host || "github.com", wantHost),
    );
    if (byRepo !== undefined) return { dir: byRepo.dir, via: "repo" };
  }
  const wantName = folderName(localDir).toLowerCase();
  if (wantName === "") return null;
  const byName = present.filter((project) => folderName(project.dir).toLowerCase() === wantName);
  return byName.length === 1 ? { dir: byName[0]!.dir, via: "name" } : null;
}

export interface LocalProjectForRemote {
  dir: string;
  name: string;
  /** Matched/linked folder on the remote machine, or `null` if setup is needed. */
  remoteDir: string | null;
  /** How it matched, when `remoteDir !== null`. */
  via: "link" | "repo" | "name" | null;
}

/**
 * Build the "Projects on This PC" list for a remote computer, filtering out
 * missing projects, deduplicating by normalized path, and resolving each
 * project's remote match.
 */
export function localProjectsForRemote<
  P extends { dir: string; exists?: boolean; repository?: GithubRepository | null },
>(
  localDirs: readonly { dir: string; name: string; gone?: boolean; repository?: GithubRepository | null }[],
  remoteProjects: readonly P[] | null | undefined,
  links?: RemoteProjectLinks | null,
): LocalProjectForRemote[] {
  const seen = new Set<string>();
  const result: LocalProjectForRemote[] = [];
  for (const entry of localDirs) {
    if (entry.gone === true) continue;
    const key = normalizeLocalPath(entry.dir);
    if (key === "" || seen.has(key)) continue;
    seen.add(key);
    const match = resolveRemoteMatch(entry.dir, null, entry, remoteProjects, links);
    result.push({
      dir: entry.dir,
      name: entry.name,
      remoteDir: match?.dir ?? null,
      via: match?.via ?? null,
    });
  }
  return result;
}

// ───────────────────────── a project's set-up command ─────────────────────────

export const SETUP_ABOUT = "Runs once in each new copy of this project, before the AI starts.";

/**
 * The set-up command of a project, as the line over a new thread shows it;
 * `null` when the project has none. `allowed`: exactly that text was allowed
 * for the project (a changed command has to be allowed again).
 */
export function setupLine(
  origin: Pick<Origin, "root" | "setup"> | null | undefined,
  trusted: Readonly<Record<string, string>> | undefined,
): { root: string; command: string; allowed: boolean } | null {
  const command = origin?.setup ?? "";
  const root = origin?.root ?? "";
  if (command.trim() === "" || root === "") return null;
  return { root, command, allowed: (trusted ?? {})[root] === command };
}

/** The allowed set-up commands with that project's changed: allowed as `command`, or (`null`) no longer. Nothing else in it changes. */
export function trustedWith(
  trusted: Readonly<Record<string, string>> | undefined,
  root: string,
  command: string | null,
): Record<string, string> {
  const { [root]: _before, ...rest } = trusted ?? {};
  return command === null ? rest : { ...rest, [root]: command };
}

/** Said while the first message of a thread waits for its own copy (and the copy's set-up command). */
export const GETTING_COPY_READY = "Getting this thread's copy ready…";

// ───────────────────────── copying a folder from this PC to another computer ─────────────────────────

export const COPY_TITLE = "Copy from this PC";

export const COPY_INSTEAD = "Copy from this PC instead…";

export const COPY_BESIDE_OPEN = "Also copy a folder beside it…";

export const copyBesideNote = (name: string, machine: string): string =>
  `Each one lands beside ${name} on ${machine}, so the two stay neighbours.`;

export const orFetchTitle = (machine: string): string => `Or let ${machine} fetch it from GitHub`;

export const COPY_ROW_DETAIL = "from this PC, as it is now";

export const onlyHereWords = (name: string): string => `${name} is only on this PC (no Git remote yet).`;

export const onlyHereAbout = (machine: string): string =>
  ` Copy it to ${machine} as it is, or choose a folder there.`;

export function thenWords(waiting: readonly string[]): string {
  if (waiting.length === 0) return "";
  return `Then: ${waiting.map(folderName).join(", ")}`;
}

export function copyAbout(hasRemote: boolean): string {
  return hasRemote
    ? "Start a thread on a connected computer so it keeps working even when this PC is off."
    : "Copy this project to a connected computer so it keeps working even when this PC is off, or connect a GitHub repository above.";
}

export function besideTicked(
  remembered: readonly string[],
  choices: readonly { name: string; dir: string }[],
): { name: string; dir: string }[] {
  if (remembered.length === 0 || choices.length === 0) return [];
  const wanted = new Set(remembered.map((name) => name.toLowerCase()));
  return choices.filter((choice) => wanted.has(choice.name.toLowerCase()));
}

export const copyLead = (machine: string): string =>
  `Octet sends the folder from this PC to ${machine} through Connect. Nothing needs to be on GitHub.`;

export const NOT_SENT = "Not sent: what a .gitignore names, such as build folders and keys.";

export function copyTravels(origin: Pick<Origin, "root"> | null | undefined): string[] {
  if (typeof origin?.root === "string" && origin.root.trim() !== "") {
    return [
      "Its whole history, with every branch.",
      "Changes you have not committed, and files that were never committed, such as notes.",
      NOT_SENT,
    ];
  }
  return ["Every file in the folder.", NOT_SENT];
}

export function copyButton(name: string, machine: string, beside: readonly string[]): string {
  if (beside.length === 0) return `Copy ${name} to ${machine}`;
  if (beside.length === 1) return `Copy ${name} and ${beside[0]} to ${machine}`;
  return `Copy ${name} and ${beside.length} folders beside it to ${machine}`;
}

export function sendTitle(flow: Pick<CloneFlow, "name" | "problem" | "send">): string {
  const send = flow.send;
  if (send == null) return "";
  if (flow.problem !== null) return `${folderName(send.project)} was not copied to ${flow.name}`;
  if (send.phase === "packing") return `Getting ${folderName(send.folder)} ready to send`;
  if (send.phase === "sending") return `Sending ${folderName(send.folder)} to ${flow.name}`;
  return `${flow.name} is unpacking ${folderName(send.folder)}`;
}

const ONE_MB = 1024 * 1024;

export function sentWords(sent: number, size: number): string {
  const total = Math.max(0, size);
  const done = Math.max(0, Math.min(sent, total));
  if (total < ONE_MB) {
    return `${Math.round(done / 1024)} of ${Math.round(total / 1024)} KB`;
  }
  return `${(done / ONE_MB).toFixed(1)} of ${(total / ONE_MB).toFixed(1)} MB`;
}

export const skippedLine = (name: string, machine: string): string =>
  `${name} is already on ${machine}, so it was left as it is.`;

export const alreadyThereWords = (name: string, where: string, machine: string): string =>
  `${name} is already in ${where} on ${machine}. Choose that folder there, or rename it there first.`;

export const besideProblem = (name: string, sentence: string): string =>
  `${name} could not be copied: ${sentence}`;

export const SEND_STOPPED = "The copy was stopped, and nothing of it was kept.";

/** Whether a folder of that name is in the list (case-insensitive); `false` for `null`. */
export function isThere(name: string, list: FolderList | null): boolean {
  if (list === null) return false;
  const want = name.trim().toLowerCase();
  if (want === "") return false;
  return (list.folders ?? []).some((entry) => entry.name.toLowerCase() === want);
}

/**
 * The folders beside the project: every folder of the parent's list except the
 * project itself and dot-folders, with whole paths built from `parentList.path`.
 */
export function besideChoices(project: string, parentList: FolderList | null): { name: string; dir: string }[] {
  if (parentList === null) return [];
  const base = parentList.path.trim();
  if (base === "") return [];
  const sep = base.includes("\\") || /^[a-zA-Z]:/.test(base) ? "\\" : "/";
  const trimmedBase = base.replace(/[\\/]+$/, "");
  const prefix = trimmedBase === "" ? sep : `${trimmedBase}${sep}`;
  const projectKey = normalizeLocalPath(project);
  const out: { name: string; dir: string }[] = [];
  for (const entry of parentList.folders ?? []) {
    if (entry.name.startsWith(".")) continue;
    const dir = `${prefix}${entry.name}`;
    if (projectKey !== "" && normalizeLocalPath(dir) === projectKey) continue;
    out.push({ name: entry.name, dir });
  }
  return out;
}

/** The folder a folder is in, or `null` for a root. */
export function parentOf(dir: string): string | null {
  const trimmed = dir.trim();
  if (trimmed === "") return null;
  const windows = /^[a-zA-Z]:/.test(trimmed) || trimmed.includes("\\");
  const sep = windows ? "\\" : "/";
  const withoutTrailing = trimmed.replace(/[\\/]+$/, "");
  if (withoutTrailing === "") return null;
  if (windows && /^[a-zA-Z]:$/.test(withoutTrailing)) return null;
  const cut = Math.max(withoutTrailing.lastIndexOf("/"), withoutTrailing.lastIndexOf("\\"));
  if (cut < 0) return null;
  if (cut === 0) return sep;
  const up = withoutTrailing.slice(0, cut);
  if (windows && /^[a-zA-Z]:$/.test(up)) return `${up}${sep}`;
  return up;
}

const TAKE_CHARS = "abcdefghijklmnopqrstuvwxyz0123456789";

/** A fresh take id: `tk` followed by 22 characters of `a–z0–9`. */
export function takeId(random: () => number = Math.random): string {
  let id = "tk";
  for (let i = 0; i < 22; i += 1) {
    const at = Math.floor(Math.max(0, Math.min(0.999999999, random())) * TAKE_CHARS.length);
    id += TAKE_CHARS[at]!;
  }
  return id;
}

/** The neighbours in the order given, without doubles and without the project, then the project. */
export function sendQueue(project: string, beside: readonly string[]): string[] {
  const projectKey = normalizeLocalPath(project);
  const seen = new Set<string>();
  if (projectKey !== "") seen.add(projectKey);
  const out: string[] = [];
  for (const dir of beside) {
    const key = normalizeLocalPath(dir);
    if (key === "" || seen.has(key)) continue;
    seen.add(key);
    out.push(dir);
  }
  out.push(project);
  return out;
}
