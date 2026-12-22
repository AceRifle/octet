// Extra context folders linked to a project or thread as read context.

import type { ClassifiedPaths } from "./types";

export const EXTRA_DIRS_CAPABILITY = "extra_dirs";

export type ExtraDirScope = "project" | "thread";

export interface ExtraDirEntry {
  path: string;
  label: string;
  scope: ExtraDirScope;
}

/** Normalize a folder path for deduplication (trim trailing slashes; case-insensitive on Windows paths). */
export function normalizeDirKey(path: string): string {
  const trimmed = path.trim().replace(/[\\/]+$/, "");
  const kept = trimmed.length > 0 ? trimmed : path.trim();
  const isWindows = /^[a-zA-Z]:[\\/]/.test(kept) || kept.startsWith("\\\\") || kept.includes("\\");
  return isWindows ? kept.replace(/\//g, "\\").toLowerCase() : kept;
}

/** Short display name for a folder path (its last path segment). */
export function folderLabel(path: string): string {
  const trimmed = path.trim().replace(/[\\/]+$/, "");
  if (!trimmed) return path;
  const parts = trimmed.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? trimmed;
}

/** Look up the project-level extra dirs matching `projectDir` (normalized key). */
export function projectExtraDirsFor(
  projectDir: string,
  projectExtraDirs?: Record<string, string[]> | null,
): string[] {
  if (!projectExtraDirs) return [];
  const target = normalizeDirKey(projectDir);
  const out: string[] = [];
  const seen = new Set<string>([target]);
  for (const [key, dirs] of Object.entries(projectExtraDirs)) {
    if (normalizeDirKey(key) !== target) continue;
    for (const dir of dirs) {
      const k = normalizeDirKey(dir);
      if (k && !seen.has(k)) {
        seen.add(k);
        out.push(dir);
      }
    }
  }
  return out;
}

/**
 * Merge project-level and thread-level extra context folders for display.
 * Project-level folders appear first; duplicates and `projectDir` itself are omitted.
 */
export function mergedExtraDirs(
  projectDir: string,
  projectExtraDirs?: Record<string, string[]> | null,
  threadExtraDirs?: readonly string[] | null,
): ExtraDirEntry[] {
  const seen = new Set<string>([normalizeDirKey(projectDir)]);
  const entries: ExtraDirEntry[] = [];

  for (const dir of projectExtraDirsFor(projectDir, projectExtraDirs)) {
    const key = normalizeDirKey(dir);
    if (!key || seen.has(key)) continue;
    seen.add(key);
    entries.push({ path: dir, label: folderLabel(dir), scope: "project" });
  }

  for (const dir of threadExtraDirs ?? []) {
    const key = normalizeDirKey(dir);
    if (!key || seen.has(key)) continue;
    seen.add(key);
    entries.push({ path: dir, label: folderLabel(dir), scope: "thread" });
  }

  return entries;
}

/** Add `incoming` folders to `existing`, deduplicating and ignoring `projectDir`. */
export function addExtraDirList(
  existing: readonly string[],
  incoming: readonly string[],
  projectDir: string,
): { next: string[]; added: string[] } {
  const seen = new Set<string>([normalizeDirKey(projectDir)]);
  const next: string[] = [];
  for (const dir of existing) {
    const key = normalizeDirKey(dir);
    if (!key || seen.has(key)) continue;
    seen.add(key);
    next.push(dir);
  }
  const added: string[] = [];
  for (const dir of incoming) {
    const key = normalizeDirKey(dir);
    if (!key || seen.has(key)) continue;
    seen.add(key);
    next.push(dir);
    added.push(dir);
  }
  return { next, added };
}

/** Remove `target` from `existing` (matching normalized folder keys). */
export function removeExtraDirList(existing: readonly string[], target: string): string[] {
  const targetKey = normalizeDirKey(target);
  return existing.filter((dir) => normalizeDirKey(dir) !== targetKey);
}

export interface DropRouteDeps {
  classifyPaths?: ((paths: string[]) => Promise<ClassifiedPaths>) | null;
  attachFiles: (files: string[]) => void;
  activeThreadId: string | null;
  remote: boolean;
  canExtraDirs: boolean;
  readOnlyOrArchived: boolean;
  linkDirs: (threadId: string, dirs: string[]) => Promise<string[]>;
  toast: (message: string) => void;
}

/**
 * Route dropped local paths: files are attached to the composer as usual,
 * while folders are linked to the active local thread as extra context.
 */
export async function routeDroppedPaths(paths: string[], deps: DropRouteDeps): Promise<void> {
  if (paths.length === 0) return;

  let files: string[] = paths;
  let dirs: string[] = [];
  if (deps.classifyPaths) {
    try {
      const classified = await deps.classifyPaths(paths);
      files = classified.files;
      dirs = classified.dirs;
    } catch {
      files = paths;
      dirs = [];
    }
  }

  if (files.length > 0) {
    deps.attachFiles(files);
  }

  if (dirs.length === 0) return;

  if (deps.remote) {
    deps.toast("Folders from this computer cannot be linked to a thread on another computer.");
    return;
  }

  if (!deps.activeThreadId || !deps.canExtraDirs || deps.readOnlyOrArchived) {
    return;
  }

  const added = await deps.linkDirs(deps.activeThreadId, dirs);
  if (added.length === 1) {
    deps.toast(`Added folder ${folderLabel(added[0]!)} as extra context.`);
  } else if (added.length > 1) {
    deps.toast(`Added ${added.length} folders as extra context.`);
  }
}
