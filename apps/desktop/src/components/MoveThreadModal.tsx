// Modal for moving an idle thread (without a git worktree copy) to another
// project folder on the same machine (`Request::ThreadMoveProject`).

import { useMemo, useState } from "react";

import { backend } from "../lib/bridge";
import { shortPath } from "../lib/format";
import { atTheComputer } from "../lib/phone";
import { projectName } from "../lib/projectpages";
import { otherProjectsForThread } from "../lib/projectrelocate";
import {
  closeMoveThread,
  moveThreadProject,
  projectsOn,
  useStore,
} from "../lib/store";
import { Dialog, Icon } from "./ui";

export function MoveThreadModal() {
  const threadId = useStore((state) => state.movingThread);
  const thread = useStore((state) => (threadId !== null ? state.threads[threadId] ?? null : null));
  const machine = useStore((state) => (threadId !== null ? (state.home[threadId] ?? null) : null));
  const home = useStore((state) => state.info?.home ?? null);
  const allProjects = useStore((state) => projectsOn(state, machine));
  const [busy, setBusy] = useState(false);

  const targets = useMemo(
    () => (thread !== null ? otherProjectsForThread(allProjects ?? [], thread) : []),
    [allProjects, thread],
  );

  if (threadId === null || thread === null) return null;

  const canPickLocal = machine === null && atTheComputer();

  const moveTo = async (dir: string) => {
    if (busy) return;
    setBusy(true);
    try {
      const updated = await moveThreadProject(thread.meta.id, dir);
      if (updated !== null) closeMoveThread();
    } finally {
      setBusy(false);
    }
  };

  const pickOther = async () => {
    if (busy || !canPickLocal) return;
    const picked = await (await backend()).pickFolder();
    if (picked === null || picked.trim() === "") return;
    await moveTo(picked);
  };

  return (
    <Dialog
      title="Move to project"
      onClose={() => {
        if (!busy) closeMoveThread();
      }}
      className="dialog-move-thread"
      actions={
        <>
          <button type="button" className="button button-plain" disabled={busy} onClick={closeMoveThread}>
            Cancel
          </button>
          {canPickLocal && (
            <button type="button" className="button button-primary" disabled={busy} onClick={() => void pickOther()}>
              Choose folder…
            </button>
          )}
        </>
      }
    >
      <p className="confirm-text">
        Choose a project to move <strong>{thread.meta.title}</strong> into. The next message will start a fresh session in that folder.
      </p>
      {targets.length > 0 ? (
        <ul className="move-thread-list" aria-label="Known projects">
          {targets.map((project) => {
            const label = projectName(project);
            const shownPath = machine === null ? shortPath(project.dir, home) : project.dir;
            return (
              <li key={project.dir}>
                <button
                  type="button"
                  className="move-thread-item"
                  disabled={busy || !project.exists}
                  title={project.dir}
                  onClick={() => void moveTo(project.dir)}
                >
                  <Icon name="folder" size={14} />
                  <span className="move-thread-item-text">
                    <span className="move-thread-item-name">{label}</span>
                    <span className="move-thread-item-path mono">{shownPath}</span>
                  </span>
                </button>
              </li>
            );
          })}
        </ul>
      ) : (
        <p className="settings-lead">
          {canPickLocal
            ? "No other known projects yet. Choose a folder below."
            : "No other known projects on this computer."}
        </p>
      )}
    </Dialog>
  );
}
