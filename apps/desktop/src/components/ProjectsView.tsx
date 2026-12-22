// The Projects page (capability `project_pages`): every project of this
// computer, and of the other computers reached, with a page of its own for
// each. A project's page is T3 Code's project settings panel
// (apps/web/src/components/settings/ProjectSettingsPanel.tsx, MIT, see
// THIRD-PARTY-NOTICES.md) with Octet's parts only: its name, its folder, its
// pin, its threads and removing it. lib/projectpages.ts has the words and
// what a row and its menu offer; the store keeps the lists.

import { useEffect, useMemo, useRef, useState, type MouseEvent } from "react";

import { folderName, shortPath } from "../lib/format";
import { isImeEvent } from "../lib/ime";
import { lineUp, runChoices, type MachineState } from "../lib/machines";
import { useKeyHints, useNarrow } from "../lib/narrow";
import { atTheComputer } from "../lib/phone";
import {
  FOLDER_GONE,
  FOLDER_NOT_FOUND,
  NAME_MAX,
  NO_PROJECTS,
  PIN_ABOUT,
  projectIn,
  projectMenu,
  projectName,
  removeAbout,
  REMOVE_TITLE,
  RESET_NAME,
  showInLabel,
  threadsIn,
  threadsWords,
  type Project,
  type ProjectFacts,
  type ProjectMenuId,
} from "../lib/projectpages";
import { showMenu } from "../lib/showmenu";
import {
  addProject,
  askToRelocateProject,
  askToRemoveProject,
  canProjectRelocate,
  changesProjects,
  closeProjects,
  filesCanGo,
  getState,
  newThread,
  openFolder,
  openHit,
  openProject,
  pinProject,
  projectsList,
  projectsOn,
  projectThreads,
  renameProject,
  showsProjects,
  useStore,
} from "../lib/store";
import { dragRegion, useWindowFrame } from "../lib/windowframe";
import { BackButton } from "./Back";
import { MissingMark, ProjectBadge, ThreadCard } from "./Sidebar";
import { Button, Dialog, Icon, IconButton, Switch } from "./ui";
import { canPutOn, copyAbout, copyButton, matchingProjectOn } from "../lib/projects";
import { can, canSendTo, closeClone, loadOrigin } from "../lib/store";
import type { Origin } from "../lib/types";
import { CloneProgress, CopyFromHere, PutOnConfirm } from "./ProjectsThere";
import { WorkSection } from "./WorkToMerge";
import { FROM_GITHUB } from "../lib/github";
import { FromGithubPanel, useUsableGithub } from "./FromGithub";
import { RepositoryRows } from "./ProjectGithub";
import { ServersSection } from "./ProjectServers";

/** The platform, for the file manager's name. */
function platform(): string {
  return typeof navigator === "undefined" ? "" : `${navigator.platform} ${navigator.userAgent}`;
}

/** What can be done with a project of a computer from here (`null`: this computer). */
function useFacts(machine: string | null, exists: boolean): ProjectFacts {
  const change = useStore((state) => changesProjects(state, machine));
  const starts = useStore((state) =>
    machine === null ? state.connect?.rights !== "look" : runChoices(state.connect, state.machines).some((there) => there.id === machine),
  );
  const relocate = useStore((state) => machine === null && change && canProjectRelocate(state, machine)) && atTheComputer();
  return { exists, starts, opens: machine === null && atTheComputer(), change, relocate };
}

/** Do what an entry of a project's menu says. */
function runProjectEntry(id: ProjectMenuId, dir: string, machine: string | null): void {
  switch (id) {
    case "project-settings":
      openProject(dir, machine);
      return;
    case "new-thread":
      newThread(dir, machine);
      return;
    case "show-folder":
      void openFolder(dir);
      return;
    case "relocate-project":
      void askToRelocateProject(dir, machine);
      return;
    case "remove-project":
      void askToRemoveProject(dir, machine);
      return;
  }
}

export function ProjectsView() {
  const page = useStore((state) => state.projectPage);
  return page === null ? <ProjectList /> : <ProjectPage key={`${page.machine ?? ""}\n${page.dir}`} dir={page.dir} machine={page.machine} />;
}

// ───────────────────────── the list ─────────────────────────

function ProjectList() {
  const narrow = useNarrow();
  const hints = useKeyHints();
  const ownFrame = useWindowFrame().own;
  const own = useStore((state) => projectsOn(state, null));
  const adds = useStore((state) => changesProjects(state, null)) && atTheComputer();
  const machines = useStore((state) => state.machines);
  /** The other computers reached that keep projects (and those whose list is known). */
  const others = useStore((state) => state.projectLists);
  const listed = Object.values(machines).filter(
    (machine) => machine.capabilities.includes("project_pages") && (lineUp(machine) || others[machine.id] !== undefined),
  );
  const nothing = (own?.length ?? 0) === 0 && listed.every((machine) => (projectsOn(getState(), machine.id)?.length ?? 0) === 0);
  // A project only on GitHub, fetched onto this computer as one of its accounts.
  const fromGithub = useUsableGithub(null).length > 0 && adds;
  const [github, setGithub] = useState(false);
  return (
    <div className="settings projects">
      <header className="settings-head" {...dragRegion(ownFrame)}>
        {narrow && <BackButton label="Close projects" />}
        <h1>Projects</h1>
        <span className="projects-head-gap" />
        {fromGithub && !nothing && (
          <Button size="small" icon="git-branch" onClick={() => setGithub(true)}>
            {FROM_GITHUB}
          </Button>
        )}
        {adds && !nothing && (
          <Button size="small" icon="folder-plus" onClick={() => void addProject()}>
            Add project
          </Button>
        )}
        <IconButton
          icon="x"
          label={hints ? "Close projects (Esc)" : "Close projects"}
          className="settings-close"
          onClick={closeProjects}
        />
      </header>
      <div className="settings-page projects-page">
        <section>
          {nothing ? (
            <div className="card projects-empty">
              <p className="setting-title">{NO_PROJECTS}</p>
              {(adds || fromGithub) && (
                <div className="projects-empty-buttons">
                  {adds && (
                    <Button icon="folder-plus" onClick={() => void addProject()}>
                      Add project
                    </Button>
                  )}
                  {fromGithub && (
                    <Button icon="git-branch" onClick={() => setGithub(true)}>
                      {FROM_GITHUB}
                    </Button>
                  )}
                </div>
              )}
            </div>
          ) : (
            own !== null && own.length > 0 && <ProjectRows projects={own} machine={null} />
          )}
          {listed.map((machine) => (
            <MachineProjects key={machine.id} machine={machine.id} name={machine.name} />
          ))}
        </section>
      </div>
      {github && <FromGithubDialog onClose={() => setGithub(false)} />}
    </div>
  );
}

/** "From GitHub…" of the Projects page: fetched onto this computer, then its page opens. */
function FromGithubDialog({ onClose }: { onClose: () => void }) {
  const fetching = useStore((state) => state.clone !== null && state.clone.machine === null && state.clone.done === null && state.clone.problem === null);
  return (
    <Dialog title={FROM_GITHUB.replace("…", "")} onClose={() => !fetching && onClose()} actions={null} className="dialog-github" noDefault>
      <FromGithubPanel
        inDialog
        machine={null}
        forDraft={false}
        onBack={onClose}
        onChosen={(dir) => {
          onClose();
          openProject(dir, null);
        }}
      />
    </Dialog>
  );
}

/** Another computer's projects, under its name. */
function MachineProjects({ machine, name }: { machine: string; name: string }) {
  const projects = useStore((state) => projectsOn(state, machine));
  if (projects === null || projects.length === 0) return null;
  return (
    <>
      <h2 className="projects-machine">{name}</h2>
      <ProjectRows projects={projects} machine={machine} />
    </>
  );
}

/** The rows of a computer's projects, in a card. */
function ProjectRows({ projects, machine }: { projects: readonly Project[]; machine: string | null }) {
  const threads = useStore((state) => state.threads);
  const homes = useStore((state) => state.home);
  const counts = useMemo(() => {
    const counted = new Map<string, number>();
    for (const project of projects) {
      counted.set(project.dir, threadsIn(threads, homes, machine, project.dir).filter((thread) => !thread.meta.archived).length);
    }
    return counted;
  }, [projects, threads, homes, machine]);
  return (
    <ul className="card project-rows" aria-label="Projects">
      {projects.map((project) => (
        <ProjectRow key={project.dir} project={project} machine={machine} threads={counts.get(project.dir) ?? 0} />
      ))}
    </ul>
  );
}

/**
 * A project in the list: its mark, its name, its folder under it (or that the
 * folder is gone), how many threads, its pin and its menu. A click opens its
 * page.
 */
function ProjectRow({ project, machine, threads }: { project: Project; machine: string | null; threads: number }) {
  const home = useStore((state) => state.info?.home ?? null);
  const facts = useFacts(machine, project.exists);
  const name = projectName(project);
  const path = machine === null ? shortPath(project.dir, home) : project.dir;
  const menu = (event: MouseEvent<HTMLButtonElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    void showMenu({
      entries: projectMenu(facts, platform()),
      at: { x: rect.right, y: rect.bottom },
      atPointer: false,
      byKey: event.detail === 0,
      onChoose: (id) => runProjectEntry(id as ProjectMenuId, project.dir, machine),
    });
  };
  return (
    <li className={`project-row ${project.exists ? "" : "project-row-gone"}`}>
      <button type="button" className="project-row-main" onClick={() => openProject(project.dir, machine)} title={project.dir}>
        <ProjectBadge name={name} none={false} />
        <span className="project-row-text">
          <span className="project-row-name">{name}</span>
          {project.exists ? (
            <span className="project-row-path mono">{path}</span>
          ) : (
            <span className="project-row-path project-row-missing">
              <Icon name="alert" size={12} />
              <span>{FOLDER_NOT_FOUND}</span>
              <span className="mono">{path}</span>
            </span>
          )}
        </span>
        <span className="project-row-count">{threadsWords(threads)}</span>
      </button>
      {!project.exists && facts.relocate === true && (
        <Button
          size="small"
          kind="primary"
          icon="folder"
          onClick={() => void askToRelocateProject(project.dir, machine)}
        >
          Point to moved folder…
        </Button>
      )}
      {facts.change ? (
        <IconButton
          icon="pin"
          size={15}
          label={project.pinned ? "Unpin project" : "Pin project"}
          aria-pressed={project.pinned}
          className={`project-pin ${project.pinned ? "project-pin-on" : ""}`}
          onClick={() => void pinProject(project.dir, machine, !project.pinned)}
        />
      ) : (
        project.pinned && (
          <span className="project-pin project-pin-on" role="img" aria-label="Pinned" title="Pinned">
            <Icon name="pin" size={15} />
          </span>
        )
      )}
      <IconButton icon="ellipsis" size={16} label="Project actions" className="project-row-more" onClick={menu} />
    </li>
  );
}

// ───────────────────────── a project's page ─────────────────────────

function ProjectPage({ dir, machine }: { dir: string; machine: string | null }) {
  const hints = useKeyHints();
  const ownFrame = useWindowFrame().own;
  const projects = useStore((state) => projectsOn(state, machine));
  const kept = useStore((state) => showsProjects(state, machine));
  const found = projectIn(projects, dir);
  const project: Project = found ?? { dir, name: null, pinned: false, exists: true, listed: false };
  const name = projectName(project);
  const facts = useFacts(machine, project.exists);
  const filesGo = useStore((state) => filesCanGo(state, found, machine));
  const machineName = useStore((state) => (machine === null ? null : (state.machines[machine]?.name ?? null)));
  const threads = useStore((state) => state.threads);
  const homes = useStore((state) => state.home);
  const archivedKept = useStore((state) => state.archivedThreads[machine ?? ""]);
  const { live, archived } = useMemo(
    () => projectThreads(getState(), dir, machine),
    // (What the store has of them: the list, where each lives, the archived ones asked for.)
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [threads, homes, archivedKept, dir, machine],
  );
  const [archivedOpen, setArchivedOpen] = useState(false);
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 30_000);
    return () => clearInterval(timer);
  }, []);
  // An engine that keeps no projects (any more): back to the threads.
  useEffect(() => {
    if (!kept) projectsList();
  }, [kept]);

  return (
    <div className="settings projects">
      <header className="settings-head" {...dragRegion(ownFrame)}>
        <IconButton icon="left" size={18} label="All projects" className="project-page-back" onClick={projectsList} />
        <h1 className="project-page-title">
          <span className="project-page-name">{name}</span>
          {machineName !== null && <span className="thread-machine">{machineName}</span>}
        </h1>
        <IconButton
          icon="x"
          label={hints ? "Close projects (Esc)" : "Close projects"}
          className="settings-close"
          onClick={closeProjects}
        />
      </header>
      <div className="settings-page projects-page">
        <section aria-label="Project">
          <div className="card">
            <div className="setting">
              <div className="setting-text">
                <label className="setting-title" htmlFor="project-name">
                  Name
                </label>
              </div>
              <div className="setting-control">
                <NameField project={project} machine={machine} disabled={!facts.change} />
              </div>
            </div>
            <div className="setting">
              <div className="setting-text">
                <p className="setting-title">Folder</p>
                {project.exists ? (
                  <p className="setting-about project-folder mono">{project.dir}</p>
                ) : (
                  <>
                    <p className="setting-about project-folder-gone">
                      <MissingMark size={13} />
                      {FOLDER_GONE}
                    </p>
                    <p className="setting-about project-folder mono">{project.dir}</p>
                  </>
                )}
              </div>
              {((project.exists && facts.opens) || facts.relocate === true) && (
                <div className="setting-control project-folder-actions">
                  {facts.relocate === true && (
                    <Button
                      size="small"
                      kind={project.exists ? undefined : "primary"}
                      icon="folder"
                      disabled={live.some(
                        (t) =>
                          t.meta.status === "running" ||
                          t.meta.status === "waiting_approval",
                      )}
                      onClick={() => void askToRelocateProject(project.dir, machine)}
                    >
                      Point to moved folder…
                    </Button>
                  )}
                  {project.exists && facts.opens && (
                    <Button size="small" icon="folder" onClick={() => void openFolder(project.dir)}>
                      {showInLabel(platform())}
                    </Button>
                  )}
                </div>
              )}
            </div>
            <RepositoryRows project={project} machine={machine} change={facts.change} />
            {machine === null && project.exists && <WorkRemotelyRow project={project} />}
            <div className="setting">
              <div className="setting-text">
                <p className="setting-title">Pin</p>
                <p className="setting-about">{PIN_ABOUT}</p>
              </div>
              <div className="setting-control">
                <Switch
                  label="Pin project"
                  checked={project.pinned}
                  disabled={!facts.change}
                  onChange={(pinned) => void pinProject(project.dir, machine, pinned)}
                />
              </div>
            </div>
          </div>
        </section>
        {project.exists && <WorkSection dir={project.dir} machine={machine} />}
        <ServersSection dir={project.dir} machine={machine} />
        <section aria-label="Threads">
          <div className="project-page-head">
            <h2>Threads</h2>
            {project.exists && facts.starts && (
              <Button size="small" icon="plus" onClick={() => newThread(project.dir, machine)}>
                New thread
              </Button>
            )}
          </div>
          {live.length === 0 ? (
            <p className="settings-lead">No threads yet.</p>
          ) : (
            <div className="cards project-threads">
              {live.map((thread) => (
                <ThreadCard key={thread.meta.id} thread={thread} depth={0} now={now} withProject={false} />
              ))}
            </div>
          )}
          {archived.length > 0 && (
            <div className="project-archived">
              <button
                type="button"
                className="project-name archived-head"
                aria-expanded={archivedOpen}
                onClick={() => setArchivedOpen(!archivedOpen)}
              >
                <span className="project-label">Archived</span>
                <span className="archived-count">{archived.length}</span>
                <Icon name={archivedOpen ? "down" : "right"} size={13} className="project-chevron" />
              </button>
              {archivedOpen && (
                <div className="cards project-threads">
                  {archived.map((thread) => (
                    <ThreadCard
                      key={thread.meta.id}
                      thread={thread}
                      depth={0}
                      now={now}
                      withProject={false}
                      onOpen={() => openHit({ thread: thread.meta.id, machine })}
                    />
                  ))}
                </div>
              )}
            </div>
          )}
        </section>
        {facts.change && (
          <section aria-label="Danger">
            <h2>Danger</h2>
            <div className="card">
              <div className="setting">
                <div className="setting-text">
                  <p className="setting-title">{REMOVE_TITLE}</p>
                  <p className="setting-about">{removeAbout(filesGo)}</p>
                </div>
                <div className="setting-control">
                  <Button size="small" kind="danger" icon="trash" onClick={() => void askToRemoveProject(project.dir, machine)}>
                    {REMOVE_TITLE}
                  </Button>
                </div>
              </div>
            </div>
          </section>
        )}
      </div>
    </div>
  );
}

/** Local project page: start a thread on an online Connect computer, or put this project there first. */
function WorkRemotelyRow({ project }: { project: Project }) {
  const connect = useStore((state) => state.connect);
  const machines = useStore((state) => state.machines);
  const canOrigin = useStore((state) => state.capabilities?.includes("projects") === true);
  const remoteLists = useStore((state) => state.projectLists);
  const targets = useMemo(() => runChoices(connect, machines), [connect, machines]);
  const [origin, setOrigin] = useState<Origin | null>(null);
  const [puttingOn, setPuttingOn] = useState<MachineState | null>(null);
  const [following, setFollowing] = useState(false);
  const clone = useStore((state) => (puttingOn !== null && state.clone?.machine === puttingOn.id ? state.clone : null));
  const canSendAny = useStore((state) => targets.some((target) => canSendTo(state, target.id)));

  useEffect(() => {
    if (!canOrigin || targets.length === 0) return;
    let current = true;
    void loadOrigin(project.dir).then((got) => current && setOrigin(got));
    return () => {
      current = false;
    };
  }, [project.dir, canOrigin, targets.length]);

  const clonedDir = following ? (clone?.done ?? null) : null;
  useEffect(() => {
    if (clonedDir === null || puttingOn === null) return;
    const targetId = puttingOn.id;
    setFollowing(false);
    setPuttingOn(null);
    closeClone();
    newThread(clonedDir, targetId);
  }, [clonedDir, puttingOn]);

  if (targets.length === 0) return null;
  const hasRemote = canPutOn(origin);

  return (
    <>
      <div className="setting">
        <div className="setting-text">
          <p className="setting-title">Work on another computer</p>
          <p className="setting-about">
            {canSendAny
              ? copyAbout(hasRemote)
              : hasRemote
                ? "Start a thread on a connected computer so it keeps working even when this PC is off."
                : "Connect or create a GitHub repository above to put this project on another computer."}
          </p>
        </div>
        <div className="setting-control remote-project-actions">
          {targets.map((target) => {
            const existing = matchingProjectOn(project.dir, origin, project, remoteLists[target.id]);
            if (existing !== null) {
              return (
                <Button key={target.id} size="small" icon="plus" onClick={() => newThread(existing.dir, target.id)}>
                  New thread on {target.name}
                </Button>
              );
            }
            const fetchable = can(getState(), "projects", target.id);
            if (hasRemote && fetchable) {
              return (
                <Button
                  key={target.id}
                  size="small"
                  icon="git-branch"
                  onClick={() => {
                    setFollowing(false);
                    setPuttingOn(target);
                  }}
                >
                  Put on {target.name}
                </Button>
              );
            }
            if (!hasRemote && canSendTo(getState(), target.id)) {
              return (
                <Button
                  key={target.id}
                  size="small"
                  icon="folder"
                  onClick={() => {
                    setFollowing(false);
                    setPuttingOn(target);
                  }}
                >
                  Copy to {target.name}
                </Button>
              );
            }
            return null;
          })}
        </div>
      </div>
      {puttingOn !== null && (hasRemote || canSendTo(getState(), puttingOn.id)) && (
        <Dialog
          title={
            hasRemote
              ? `Put ${projectName(project)} on ${puttingOn.name}`
              : copyButton(projectName(project), puttingOn.name, [])
          }
          onClose={() => {
            if (following && clone !== null && clone.done === null && clone.problem === null) return;
            setFollowing(false);
            setPuttingOn(null);
            closeClone();
          }}
          actions={null}
          noDefault
        >
          {following && clone !== null && clone.done === null ? (
            <CloneProgress />
          ) : hasRemote ? (
            <PutOnConfirm
              machine={puttingOn}
              put={{ project: project.dir, origin }}
              forDraft={false}
              onStart={() => setFollowing(true)}
              onBack={() => {
                setFollowing(false);
                setPuttingOn(null);
              }}
            />
          ) : (
            <div className="clone-there">
              <CopyFromHere
                machine={puttingOn}
                localDir={project.dir}
                forDraft={false}
                onStart={() => setFollowing(true)}
                primary
              />
            </div>
          )}
        </Dialog>
      )}
    </>
  );
}

/**
 * The project's name, saved on Enter or when the field is left (as T3 Code's):
 * an empty one gives the folder's name back; the reset button beside it does
 * so too, and is there only while the project has a name of its own. Escape
 * puts back what was there.
 */
function NameField({ project, machine, disabled }: { project: Project; machine: string | null; disabled: boolean }) {
  const shown = projectName(project);
  const [typed, setTyped] = useState(shown);
  const shownNow = useRef(shown);
  shownNow.current = shown;
  /** Escape was pressed: leaving the field saves nothing. */
  const dropped = useRef(false);
  useEffect(() => setTyped(shown), [shown]);
  const save = () => {
    if (dropped.current) {
      dropped.current = false;
      setTyped(shownNow.current);
      return;
    }
    const next = typed.trim();
    const own = project.name ?? "";
    // Nothing changed (the folder's name typed for a project without a name of its own is no name of its own).
    if (next === own || (own === "" && next === folderName(project.dir))) {
      setTyped(shownNow.current);
      return;
    }
    void renameProject(project.dir, machine, next).then((saved) => {
      if (!saved) setTyped(shownNow.current);
    });
  };
  return (
    <div className="project-name-control">
      {project.name !== null && !disabled && (
        <IconButton
          icon="rotate-ccw"
          size={14}
          label={RESET_NAME}
          className="setting-reset"
          onClick={() => void renameProject(project.dir, machine, "")}
        />
      )}
      <input
        id="project-name"
        className="text-input project-name-input"
        type="text"
        value={typed}
        maxLength={NAME_MAX}
        spellCheck={false}
        autoComplete="off"
        aria-label="Project name"
        disabled={disabled}
        onChange={(event) => setTyped(event.target.value)}
        onBlur={save}
        onKeyDown={(event) => {
          if (isImeEvent(event)) return;
          if (event.key === "Enter") event.currentTarget.blur();
          else if (event.key === "Escape") {
            // (Not the page's Escape: the field lets go of what was typed.)
            event.preventDefault();
            dropped.current = true;
            event.currentTarget.blur();
          }
        }}
      />
    </div>
  );
}
