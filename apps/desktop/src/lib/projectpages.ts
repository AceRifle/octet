// The projects as the page shows them (capability `project_pages`, stage
// 12): each computer's engine keeps a name, a pin and whether the folder is
// still there; the page joins that with the folders this window remembers
// and the folders of the threads it has. Here, without the page: the one
// function that names a project, the order (pinned first, then by name; a
// missing folder last in the pickers), what a row and the menus offer, and
// the question before a project is removed. The project's page is T3 Code's
// project settings panel (MIT, see THIRD-PARTY-NOTICES.md) in Octet's words.

import type { Question } from "./confirm";
import { folderName } from "./format";
import type { MenuEntry } from "./menu";
import type { GithubRepository, ProjectInfo, ThreadSnapshot } from "./types";

/** The engine keeps projects: their names, pins and removal. */
export const PROJECT_PAGES = "project_pages";
/** The engine can delete a project's folder and files with it. */
export const PROJECT_FILES = "project_files";
/** The tick box of the question before a project is removed. */
export const FILES_CHECK = "Also delete the folder and its files";
/** Said over the engine's sentence when a removed project's folder could not be deleted. */
export const FILES_KEPT = "Files not deleted";

/** Where a project's folder is gone: in the warning colour, where its path would be. */
export const FOLDER_NOT_FOUND = "Folder not found";
/** The project's page, in its Folder row, when the folder is gone. */
export const FOLDER_GONE = "This folder is no longer there.";
/** A "+" (a new thread there) that cannot be used because the folder is gone. */
export const NO_FOLDER_TITLE = "The folder is no longer there.";
export const NO_PROJECTS = "No projects yet.";
export const PIN_ABOUT = "Pinned projects come first in project pickers.";
export const REMOVE_TITLE = "Remove project";
export const REMOVE_ABOUT = "Deletes the project entry and its threads. Files on disk are not touched.";
/** `REMOVE_ABOUT` for a project whose folder can be deleted with it (the tick box of `removeQuestion`). */
export const REMOVE_ABOUT_FILES =
  "Deletes the project entry and its threads. You are asked whether its folder and files are deleted too.";

/** What the project's page says of removing it: `files`, whether its folder can be deleted with it. */
export function removeAbout(files: boolean): string {
  return files ? REMOVE_ABOUT_FILES : REMOVE_ABOUT;
}
export const RESET_NAME = "Reset project name to default";
/** The engine's sentence while a project is being removed. */
export const BEING_REMOVED = "This project is being removed.";
/** At most this many characters in a project's name (the engine's limit). */
export const NAME_MAX = 80;

/** A project as the page shows it. */
export interface Project {
  /** The folder, as its threads (or the engine) write it. */
  dir: string;
  /** The person's own name for it; `null`: its folder's name is shown. */
  name: string | null;
  pinned: boolean;
  /** `false`: the engine says the folder is gone. */
  exists: boolean;
  /** The engine lists it (else only this window remembers it, or a thread just made there). */
  listed: boolean;
  /** The command run after a Merge all (capability `project_merge`); missing or `null`: none. */
  check?: string | null;
  /** Its repository on GitHub, the remote that points at it, whether that is SSH, and its account (capability `github_accounts`). */
  repository?: GithubRepository | null;
  remote?: string | null;
  over_ssh?: boolean;
  github_account?: string | null;
  /** Its engine would delete the folder with it (capability `project_files`). */
  files_removable?: boolean;
}

/** The GitHub fields of a project as its engine gave them (only those it gave). */
export function githubFieldsOf(info: Pick<ProjectInfo, "repository" | "remote" | "over_ssh" | "github_account"> | undefined): Partial<Project> {
  if (info === undefined) return {};
  return {
    ...(info.repository != null ? { repository: info.repository } : {}),
    ...(typeof info.remote === "string" && info.remote !== "" ? { remote: info.remote } : {}),
    ...(info.over_ssh === true ? { over_ssh: true } : {}),
    ...(typeof info.github_account === "string" && info.github_account !== "" ? { github_account: info.github_account } : {}),
  };
}

// ───────────────────────── folders ─────────────────────────

/**
 * A folder as it is compared, as the engine compares them: no separator at
 * the end; a Windows path (a drive letter or a `\`) without regard to case
 * or to `/` and `\`; any other path exactly.
 */
export function folderKey(dir: string): string {
  const windows = /^[a-zA-Z]:/.test(dir) || dir.includes("\\");
  if (!windows) return dir.length > 1 ? dir.replace(/\/+$/, "") : dir;
  return dir.replace(/\//g, "\\").replace(/\\+$/, "").toLowerCase();
}

export function sameFolder(a: string, b: string): boolean {
  return folderKey(a) === folderKey(b);
}

// ───────────────────────── the name ─────────────────────────

/** A project's name: the person's name for it when it has one, else its folder's name. */
export function projectName(project: { dir: string; name?: string | null }): string {
  const own = project.name?.trim() ?? "";
  return own !== "" ? own : folderName(project.dir);
}

/** The project of a folder in a list (`undefined`: not in it). */
export function projectIn(projects: readonly Project[] | null, dir: string): Project | undefined {
  if (projects === null) return undefined;
  const key = folderKey(dir);
  return projects.find((project) => folderKey(project.dir) === key);
}

/** The name of a folder's project, as the list has it; the folder's own name when the list does not have it. */
export function nameIn(projects: readonly Project[] | null, dir: string): string {
  const project = projectIn(projects, dir);
  return project === undefined ? folderName(dir) : projectName(project);
}

// ───────────────────────── the list ─────────────────────────

/** Compared by the characters' codes, as the engine does: not by a language's rules. */
function byCodes(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

/** The engine's order: pinned first, then by the name shown (case does not count), then by the folder. */
export function projectOrder(a: Project, b: Project): number {
  return (
    Number(b.pinned) - Number(a.pinned) ||
    byCodes(projectName(a).toLowerCase(), projectName(b).toLowerCase()) ||
    byCodes(folderKey(a.dir), folderKey(b.dir))
  );
}

/**
 * The projects of a computer: the engine's list, then the folders this
 * window remembers and the folders of the threads it has, each folder once.
 * (A thread made in a new folder, and a folder remembered but never worked
 * in, are not in the engine's list until it is asked again, or at all.)
 */
export function joinProjects(
  listed: readonly ProjectInfo[],
  remembered: readonly string[],
  threadFolders: readonly string[],
): Project[] {
  const found = new Map<string, Project>();
  for (const info of listed) {
    const key = folderKey(info.dir);
    if (found.has(key)) continue;
    found.set(key, {
      dir: info.dir,
      name: typeof info.name === "string" && info.name.trim() !== "" ? info.name : null,
      pinned: info.pinned === true,
      exists: info.exists !== false,
      listed: true,
      ...(typeof info.check === "string" && info.check.trim() !== "" ? { check: info.check } : {}),
      ...githubFieldsOf(info),
      ...(info.files_removable === true ? { files_removable: true } : {}),
    });
  }
  for (const dir of [...threadFolders, ...remembered]) {
    const key = folderKey(dir);
    if (dir.trim() === "" || found.has(key)) continue;
    found.set(key, { dir, name: null, pinned: false, exists: true, listed: false });
  }
  return [...found.values()].sort(projectOrder);
}

/** The order of a picker: pinned first, then by name, and a folder that is gone last. */
export function pickerOrder(projects: readonly Project[]): Project[] {
  return [...projects].sort((a, b) => Number(!a.exists) - Number(!b.exists) || projectOrder(a, b));
}

/**
 * The sidebar's groups with the pinned projects' groups first, each part in
 * the order it had (the newest first); a group that is no folder stays where
 * it was (last). `pinned`: whether a group's project is pinned (its
 * computer's list says).
 */
export function pinnedGroupsFirst<G extends { project: string; noProject?: true }>(
  groups: readonly G[],
  pinned: (group: G) => boolean,
): G[] {
  const first = (group: G) => group.noProject !== true && pinned(group);
  return [...groups.filter(first), ...groups.filter((group) => !first(group))];
}

/** What marks a pinned project of a computer (`null`: this one), for `pinnedKeys`. */
export function pinKey(machine: string | null, dir: string): string {
  return `${machine ?? ""}\n${folderKey(dir)}`;
}

// ───────────────────────── a project's threads ─────────────────────────

/**
 * A project's own threads among these (not a sub-agent's, nor one without a
 * project), newest first. `on`: the computer the project is on (`null`:
 * this one), as `home` says where each thread lives.
 */
export function threadsIn(
  threads: Readonly<Record<string, ThreadSnapshot>> | readonly ThreadSnapshot[],
  home: Readonly<Record<string, string>>,
  on: string | null,
  dir: string,
): ThreadSnapshot[] {
  const all = Array.isArray(threads) ? threads : Object.values(threads);
  const known = new Set(all.map((thread) => thread.meta.id));
  const key = folderKey(dir);
  return all
    .filter(
      (thread) =>
        thread.meta.no_project !== true &&
        (thread.meta.parent === null || !known.has(thread.meta.parent)) &&
        (home[thread.meta.id] ?? null) === on &&
        folderKey(thread.meta.project_dir) === key,
    )
    .sort((a, b) => Date.parse(b.meta.created_at) - Date.parse(a.meta.created_at));
}

/** "3 threads", "1 thread"; nothing for none. */
export function threadsWords(count: number): string {
  if (count <= 0) return "";
  return count === 1 ? "1 thread" : `${count} threads`;
}

// ───────────────────────── what is offered ─────────────────────────

/** What decides a project's menus and buttons. */
export interface ProjectFacts {
  /** Its folder is there. */
  exists: boolean;
  /** A thread can be started on its computer from here. */
  starts: boolean;
  /** Its folder is on this computer and this is a computer: it can be shown in the file manager. */
  opens: boolean;
  /** It may be renamed, pinned and removed from here (not by a device that may only look). */
  change: boolean;
  /** Its folder can be re-pointed locally (capability `project_relocate`, local computer, may act). */
  relocate?: boolean;
}

/** The file manager's entry, by the platform's name for it. */
export function showInLabel(platform: string): string {
  const normalized = platform.toLowerCase();
  if (normalized.includes("mac")) return "Show in Finder";
  if (normalized.includes("win")) return "Show in File Explorer";
  return "Show in Files";
}

export type ProjectMenuId = "project-settings" | "new-thread" | "show-folder" | "relocate-project" | "remove-project";

/** The "…" of a row of the Projects page. */
export function projectMenu(facts: ProjectFacts, platform: string): MenuEntry<ProjectMenuId>[] {
  const entries: MenuEntry<ProjectMenuId>[] = [];
  if (!facts.exists && facts.relocate === true) {
    entries.push({ id: "relocate-project", label: "Point to moved folder…" });
  }
  entries.push({ id: "project-settings", label: "Project settings" });
  if (facts.exists && facts.starts) entries.push({ id: "new-thread", label: "New thread" });
  if (facts.exists && facts.opens) entries.push({ id: "show-folder", label: showInLabel(platform) });
  if (facts.exists && facts.relocate === true) {
    entries.push({ id: "relocate-project", label: "Point to moved folder…" });
  }
  if (facts.change) entries.push({ id: "remove-project", label: REMOVE_TITLE, destructive: true });
  return entries;
}

/** What the project's heading in the list offers after its own entries (`pages`: the engine keeps projects). */
export function headExtras(pages: boolean, change: boolean): MenuEntry<ProjectMenuId>[] {
  if (!pages) return [];
  const entries: MenuEntry<ProjectMenuId>[] = [{ id: "project-settings", label: "Project settings", separatorBefore: true }];
  if (change) entries.push({ id: "remove-project", label: REMOVE_TITLE, destructive: true });
  return entries;
}

// ───────────────────────── removing ─────────────────────────

/** A project's folder that can be deleted with it: its whole path, and its computer's name (`null`: this computer). */
export interface FolderToDelete {
  dir: string;
  computer: string | null;
}

/**
 * The question before a project is removed, in Octet's own dialog. `files`:
 * the folder can be deleted with it (its engine says so and can), and where
 * it is; then a tick box, unticked, offers that.
 */
export function removeQuestion(name: string, threads: number, exists: boolean, files: FolderToDelete | null = null): Question {
  const first =
    threads <= 0
      ? "It leaves Octet's lists."
      : threads === 1
        ? "Its thread is deleted from Octet."
        : `Its ${threads} threads are deleted from Octet.`;
  if (files !== null) {
    const where = files.computer ?? "this computer";
    return {
      title: `Remove ${name}?`,
      body: `${first} The folder and its files stay unless you tick the box below.`,
      yes: REMOVE_TITLE,
      destroys: true,
      check: {
        label: FILES_CHECK,
        note: `${files.dir} on ${where} is deleted for good. This cannot be undone: anything in it that is not saved somewhere else is lost.`,
      },
    };
  }
  const second = exists ? "The folder and its files are not touched." : "Its folder is already gone.";
  return { title: `Remove ${name}?`, body: `${first} ${second}`, yes: REMOVE_TITLE, destroys: true };
}

/** What is sent for a new name: an empty one (or only spaces) takes the person's name away. */
export function nameToSend(typed: string): string {
  return typed.trim();
}
