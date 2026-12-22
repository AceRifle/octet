import type { Question } from "./confirm";
import type { ProjectInfo, ThreadSnapshot } from "./types";

/** Engine capability for moving a thread to another project or re-pointing a moved project folder. */
export const PROJECT_RELOCATE = "project_relocate";

/** Normalized folder comparison matching the engine's `folder_key` rules. */
export function sameProjectFolder(a: string, b: string): boolean {
  const norm = (value: string) => value.replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();
  return norm(a) === norm(b);
}

/** Whether a thread is currently active/busy (running or waiting for approval). */
function isThreadBusy(thread: ThreadSnapshot): boolean {
  const status = thread.meta.status;
  return status === "running" || status === "waiting_approval";
}

/**
 * Whether a thread can be moved to another project:
 * hidden when engine lacks `project_relocate`, or thread is busy, archived,
 * a sub-agent, a side question, or has its own git worktree copy.
 */
export function canMoveThread(thread: ThreadSnapshot, hasCapability: boolean): boolean {
  if (!hasCapability) return false;
  const meta = thread.meta;
  if (meta.archived) return false;
  if (isThreadBusy(thread)) return false;
  if (meta.parent != null) return false;
  if (meta.side_of != null) return false;
  if (meta.workspace != null) return false;
  return true;
}

/** Whether a project can be re-pointed to a moved folder on disk. */
export function canRelocateProject(hasCapability: boolean, busy: boolean): boolean {
  return hasCapability && !busy;
}

/** Other known projects on the same machine that `thread` can be moved into. */
export function otherProjectsForThread(
  projects: readonly ProjectInfo[],
  thread: ThreadSnapshot,
): ProjectInfo[] {
  if (thread.meta.no_project) {
    return [...projects];
  }
  return projects.filter((project) => !sameProjectFolder(project.dir, thread.meta.project_dir));
}

/** Confirmation question before re-pointing a moved project folder. */
export function relocateQuestion(from: string, to: string, threads: number): Question {
  const detail =
    threads <= 0
      ? "Project settings and automations will be updated to point to the new folder."
      : threads === 1
        ? "1 thread, along with project settings and automations, will be updated to point to the new folder."
        : `${threads} threads, along with project settings and automations, will be updated to point to the new folder.`;
  return {
    title: "Point project to moved folder?",
    body: `${from}\n→ ${to}`,
    detail,
    yes: "Point to folder",
  };
}
