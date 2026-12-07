// The plain pickers: project folder, model, where it works and permission
// mode. Each shows the current choice and opens a small panel to change it.
// Given a function to call instead (`onChoose`), a picker changes nothing
// itself: that is how the automation editor uses them. The message box has
// its own (ComposerModelPicker.tsx, RunStrip.tsx); its project folder control
// is the one here, drawn as the strip's (`look="strip"`).

import { useEffect, useRef, useState, type FormEvent } from "react";

import { isUntried, UNTRIED_ABOUT, UNTRIED_BADGE, UNTRIED_TAG } from "../lib/accounts";
import { ISOLATIONS } from "../lib/runstrip";
import { PROFILE_ABOUT, withModel } from "../lib/picker";
import {
  folderName,
  isProgramsChoice,
  modelName,
  PERMISSIONS,
  PROGRAMS_CHOICE,
  permissionLabel,
  profileSummary,
  shortPath,
  targetLabel,
} from "../lib/format";
import { folderInside, needsUpdateForFolders, type MachineState } from "../lib/machines";
import {
  askForFolder,
  askToRemoveProject,
  can,
  canSendTo,
  changesProjects,
  projectNameOf,
  projectsOn,
  refreshProjects,
  catalogOf,
  chooseIsolation,
  choosePermission,
  chooseProfile,
  chooseNoProject,
  chooseProject,
  draftFolderOn,
  chooseTarget,
  closeClone,
  getState,
  linkLocalProjectToRemote,
  loadFolders,
  openFolder,
  openSettings,
  pickProject,
  profilesOf,
  remoteLinksOf,
  standInFolders,
  standInOf,
  useStore,
} from "../lib/store";
import { hasNoProject, NO_PROJECT, NO_PROJECT_CAPABILITY, NO_PROJECT_CHOICE, NO_PROJECT_DETAIL } from "../lib/noproject";
import { atTheComputer } from "../lib/phone";
import { FOLDER_NOT_FOUND, pickerOrder, projectIn, projectName, sameFolder, type Project } from "../lib/projectpages";
import type { FolderList, Isolation, PermissionMode, Target } from "../lib/types";
import { CLONE_TITLE, COPY_ROW_DETAIL, copyButton, localProjectsForRemote, resolveRemoteMatch } from "../lib/projects";
import { FROM_GITHUB } from "../lib/github";
import { FromGithubPanel, useUsableGithub } from "./FromGithub";
import {
  CloneForm,
  CloneProgress,
  CopyFromHere,
  LocalProjectSetup,
  PutOnConfirm,
  PutOnRow,
  useProjectHere,
  usePutOn,
} from "./ProjectsThere";
import { Button, Choice, Icon, type IconName, Popover, Spinner, Switch } from "./ui";

/** How a picker's button looks: a pill, or a control of the strip under the message box (T3 Code's xs ComposerControl). */
export type PickerLook = "pill" | "strip";

function Pill({
  icon,
  label,
  title,
  open,
  onClick,
  warn,
  look = "pill",
}: {
  icon: IconName;
  label: string;
  title: string;
  open?: boolean;
  onClick: () => void;
  warn?: boolean;
  look?: PickerLook;
}) {
  if (look === "strip") {
    return (
      <button
        type="button"
        className={`cc cc-xs ${open ? "cc-open" : ""} ${warn ? "cc-warn" : ""}`}
        title={title}
        onClick={onClick}
        aria-expanded={open}
      >
        <Icon name={icon} size={12} />
        <span className="cc-text">{label}</span>
        {open !== undefined && <Icon name="down" size={12} className="cc-caret" />}
      </button>
    );
  }
  return (
    <button
      type="button"
      className={`pill ${open ? "pill-open" : ""} ${warn ? "pill-warn" : ""}`}
      title={title}
      onClick={onClick}
      aria-expanded={open}
    >
      <Icon name={icon} size={14} />
      <span className="pill-label">{label}</span>
      {open !== undefined && <Icon name="down" size={12} className="pill-caret" />}
    </button>
  );
}

// ───────────────────────── project ─────────────────────────

/** For a thread that exists the folder is fixed; clicking shows it. */
export function ProjectPill({
  project,
  here = true,
  noProject = false,
  machine = null,
}: {
  project: string;
  here?: boolean;
  noProject?: boolean;
  /** The computer the thread is on (`null`: this one), for its project's name there. */
  machine?: string | null;
}) {
  const home = useStore((state) => state.info?.home ?? null);
  const name = useStore((state) => projectNameOf(state, project, machine));
  if (noProject) {
    // Just a conversation: its folder is its own, and named as such.
    if (!here || !atTheComputer()) {
      return (
        <span className="pill pill-static" title={NO_PROJECT_DETAIL}>
          <Icon name="no-project" size={14} />
          <span className="pill-label">{NO_PROJECT}</span>
        </span>
      );
    }
    return (
      <Pill
        icon="no-project"
        label={NO_PROJECT}
        title={`${NO_PROJECT_DETAIL} Click to open this thread's folder.`}
        onClick={() => void openFolder(project)}
      />
    );
  }
  // A folder of another computer is named, and cannot be opened from here (nor any folder from a phone).
  if (!here || !atTheComputer()) {
    return (
      <span className="pill pill-static" title={project}>
        <Icon name="folder" size={14} />
        <span className="pill-label">{name}</span>
      </span>
    );
  }
  return (
    <Pill
      icon="folder"
      label={name}
      title={`${shortPath(project, home)} — click to open the folder`}
      onClick={() => void openFolder(project)}
    />
  );
}

export function ProjectPicker({
  value,
  onChoose,
  look = "pill",
}: {
  /** With `onChoose`: the folder chosen so far. */
  value?: string | null;
  /** Called with the folder instead of setting the next thread's. */
  onChoose?: (folder: string) => void;
  look?: PickerLook;
} = {}) {
  const drafted = useStore((state) => state.draft.project);
  const project = onChoose ? (value ?? null) : drafted;
  const choose = onChoose ?? chooseProject;
  /** "No project folder" is offered for the next thread (not for an automation), by an engine that can. */
  const offersNone = useStore((state) => can(state, NO_PROJECT_CAPABILITY, null)) && onChoose === undefined;
  /** The next thread is just a conversation: chosen so, or the first thread on a fresh computer. */
  const none = useStore((state) => draftFolderOn(state, null).kind === "none") && onChoose === undefined;
  const recent = useStore((state) => state.recentProjects);
  const threads = useStore((state) => state.threads);
  const home = useStore((state) => state.info?.home ?? null);
  const homes = useStore((state) => state.home);
  // A phone has no folder window: the folders of the computer that stands in are listed by it.
  const standIn = useStore(standInOf);
  const [browsing, setBrowsing] = useState(false);
  /** "From GitHub…" is open in the panel (at the computer). */
  const [github, setGithub] = useState(false);
  /** The projects its engine keeps (`null`: it keeps none, and the folders used before are listed). */
  const projects = useStore((state) => projectsOn(state, null));
  const chosenName = useStore((state) => (project === null ? "" : projectNameOf(state, project, null)));
  // Folders used before: remembered ones first, then those of existing threads.
  const known = [...recent];
  for (const thread of Object.values(threads)) {
    // (A thread on another computer works in a folder of that computer, not of this one;
    // a thread without a project works in a folder of its own, which is no project.)
    if (thread.meta.id in homes || hasNoProject(thread.meta)) continue;
    const folder = thread.meta.project_dir;
    if (!known.some((entry) => entry.toLowerCase() === folder.toLowerCase())) known.push(folder);
  }
  /** With projects: pinned first, then by name, a folder that is gone last (greyed, to be removed). */
  const ordered = projects === null ? null : pickerOrder(projects);
  const present =
    ordered === null
      ? known.slice(0, 10).map((dir) => ({ dir, name: folderName(dir) }))
      : ordered
          .filter((entry) => entry.exists)
          .slice(0, 10)
          .map((entry) => ({ dir: entry.dir, name: projectName(entry) }));
  const missing = ordered === null ? [] : ordered.filter((entry) => !entry.exists);
  return (
    <Popover
      width={380}
      sheet={look === "strip"}
      side={look === "strip" ? "top" : undefined}
      button={({ open, toggle }) => (
        <Pill
          look={look}
          icon={none ? "no-project" : "folder"}
          label={none ? NO_PROJECT : project === null ? "Choose project folder" : chosenName}
          title={
            none
              ? NO_PROJECT_DETAIL
              : project !== null
                ? shortPath(project, home)
                : onChoose
                  ? "The folder the work is done in"
                  : "The folder this thread will work in"
          }
          open={open}
          onClick={() => {
            setBrowsing(false);
            setGithub(false);
            // (A folder may have been deleted since: the projects are asked for again.)
            if (!open) refreshProjects(null);
            toggle();
          }}
          warn={project === null && !none}
        />
      )}
    >
      {(close) =>
        browsing && standIn !== null ? (
          <FolderBrowser
            machine={standInFolders(getState())!}
            start={project}
            onUse={(folder) => choose(folder)}
            onClose={() => {
              setBrowsing(false);
              close();
            }}
          />
        ) : github && atTheComputer() ? (
          <div className="panel">
            <FromGithubPanel
              machine={null}
              forDraft={onChoose === undefined}
              onChosen={(dir) => {
                setGithub(false);
                choose(dir);
                close();
              }}
              onBack={() => setGithub(false)}
            />
          </div>
        ) : (
        <div className="panel">
          <p className="panel-title">Project folder</p>
          <div className="panel-list">
            {offersNone && (
              <Choice
                title={NO_PROJECT_CHOICE}
                detail={NO_PROJECT_DETAIL}
                selected={none}
                onClick={() => {
                  chooseNoProject(null);
                  close();
                }}
              />
            )}
            {present.map((folder) => (
              <Choice
                key={folder.dir}
                title={folder.name}
                detail={shortPath(folder.dir, home)}
                selected={folder.dir === project}
                onClick={() => {
                  choose(folder.dir);
                  close();
                }}
              />
            ))}
            {missing.map((entry) => (
              <MissingChoice key={entry.dir} project={entry} machine={null} onRemove={close} />
            ))}
            {present.length === 0 && missing.length === 0 && <p className="panel-note">The AI works inside the folder you choose here.</p>}
          </div>
          {(atTheComputer() || standIn !== null) && (
            <div className="panel-foot">
              <button
                type="button"
                className="link"
                onClick={() => {
                  if (!atTheComputer()) {
                    setBrowsing(true);
                    return;
                  }
                  close();
                  if (onChoose) void askForFolder().then((folder) => folder !== null && onChoose(folder));
                  else void pickProject();
                }}
              >
                Choose another folder…
              </button>
              {atTheComputer() && <FromGithubLink machine={null} onClick={() => setGithub(true)} />}
            </div>
          )}
        </div>
        )
      }
    </Popover>
  );
}

// ───────────────────────── a folder of another computer ─────────────────────────

/**
 * The folder the next thread works in on another computer. The folders are
 * that computer's, so they are listed by it instead of by this computer's
 * own "choose a folder" window.
 */
export function RemoteProjectPicker({ machine, look = "pill" }: { machine: MachineState; look?: PickerLook }) {
  const project = machine.draft.project;
  const none = useStore((state) => draftFolderOn(state, machine.id).kind === "none");
  const chosenName = useStore((state) => (project === null ? "" : projectNameOf(state, project, machine.id)));
  return (
    <Popover
      width={420}
      sheet={look === "strip"}
      side={look === "strip" ? "top" : undefined}
      button={({ open, toggle }) => (
        <Pill
          look={look}
          icon={none ? "no-project" : "folder"}
          label={none ? NO_PROJECT : project === null ? "Choose project folder" : chosenName}
          title={
            none
              ? NO_PROJECT_DETAIL
              : project !== null
                ? `${project} on ${machine.name}`
                : `The folder on ${machine.name} this thread will work in`
          }
          open={open}
          onClick={() => {
            if (!open) {
              refreshProjects(machine.id);
              if (atTheComputer()) refreshProjects(null);
            }
            toggle();
          }}
          warn={project === null && !none}
        />
      )}
    >
      {(close) => <RemoteProjectPanel machine={machine} onClose={close} />}
    </Popover>
  );
}

type RemotePanelView =
  | { kind: "projects" }
  | { kind: "setup"; localDir: string }
  | { kind: "link-browse"; localDir: string }
  | { kind: "browse" }
  | { kind: "clone" }
  | { kind: "github" };

function RemoteProjectPanel({ machine, onClose }: { machine: MachineState; onClose: () => void }) {
  const threads = useStore((state) => state.threads);
  const homes = useStore((state) => state.home);
  const home = useStore((state) => state.info?.home ?? null);
  const recentLocal = useStore((state) => state.recentProjects);
  const localProjects = useStore((state) => projectsOn(state, null));
  const remoteProjects = useStore((state) => projectsOn(state, machine.id));
  const remoteLinks = useStore((state) => remoteLinksOf(state, machine.id));
  const canFetch = useStore((state) => can(state, "projects", machine.id) && state.connect?.rights !== "look");
  const canNone = useStore((state) => can(state, NO_PROJECT_CAPABILITY, machine.id));
  const none = useStore((state) => draftFolderOn(state, machine.id).kind === "none");
  const clone = useStore((state) => (state.clone?.machine === machine.id ? state.clone : null));
  const [view, setView] = useState<RemotePanelView>({ kind: "projects" });
  const startedHere = useRef(false);

  useEffect(() => {
    const before = getState().clone;
    if (before?.machine === machine.id) {
      if (before.done !== null || before.problem !== null) closeClone();
      else startedHere.current = true;
    }
  }, [machine.id]);

  const cloned = clone?.done ?? null;
  useEffect(() => {
    if (cloned === null || !startedHere.current) return;
    startedHere.current = false;
    closeClone();
    setView({ kind: "projects" });
    onClose();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [cloned]);

  if (clone !== null && clone.done === null) {
    return (
      <div className="panel folder-browser">
        <CloneProgress />
      </div>
    );
  }
  if (view.kind === "setup") {
    return (
      <div className="panel folder-browser">
        <LocalProjectSetup
          machine={machine}
          localDir={view.localDir}
          onStartClone={() => {
            startedHere.current = true;
          }}
          onPickExisting={() => setView({ kind: "link-browse", localDir: view.localDir })}
          onClose={onClose}
          onBack={() => setView({ kind: "projects" })}
        />
      </div>
    );
  }
  if (view.kind === "link-browse") {
    const localName = projectNameOf(getState(), view.localDir, null);
    return (
      <FolderBrowser
        machine={machine}
        heading={`Choose the folder on ${machine.name} for ${localName}`}
        onUse={(path) => {
          linkLocalProjectToRemote(machine.id, view.localDir, path);
          chooseProject(path, machine.id);
        }}
        onBack={() => setView({ kind: "setup", localDir: view.localDir })}
        onClose={onClose}
      />
    );
  }
  if (view.kind === "browse") {
    return <FolderBrowser machine={machine} onBack={() => setView({ kind: "projects" })} onClose={onClose} />;
  }
  if (view.kind === "clone" && canFetch) {
    return (
      <div className="panel folder-browser">
        <CloneForm
          machine={machine}
          forDraft={true}
          onStart={() => {
            startedHere.current = true;
          }}
          onBack={() => setView({ kind: "projects" })}
        />
      </div>
    );
  }
  if (view.kind === "github" && canFetch) {
    return (
      <div className="panel folder-browser">
        <FromGithubPanel
          machine={machine.id}
          forDraft={true}
          onStart={() => {
            startedHere.current = true;
          }}
          onChosen={(path) => {
            chooseProject(path, machine.id);
            onClose();
          }}
          onBack={() => setView({ kind: "projects" })}
        />
      </div>
    );
  }

  // Known/recent projects on the remote computer.
  const remoteRecent = [...machine.recent];
  for (const [id, thread] of Object.entries(threads)) {
    if (homes[id] === machine.id && !hasNoProject(thread.meta) && !remoteRecent.includes(thread.meta.project_dir)) {
      remoteRecent.push(thread.meta.project_dir);
    }
  }
  if (remoteProjects !== null) {
    for (const entry of remoteProjects) {
      if (!remoteRecent.some((dir) => sameFolder(dir, entry.dir))) remoteRecent.push(entry.dir);
    }
  }
  const remoteShown =
    remoteProjects === null
      ? remoteRecent.map((dir) => ({ dir, name: folderName(dir), gone: false, pinned: false }))
      : recentOrder(remoteRecent, remoteProjects);

  // Known/recent local PC projects (only when at the computer).
  const showLocal = atTheComputer();
  const localShown = (() => {
    if (!showLocal) return [];
    const localRecent = [...recentLocal];
    for (const [id, thread] of Object.entries(threads)) {
      if (
        !(id in homes) &&
        !hasNoProject(thread.meta) &&
        !localRecent.some((dir) => sameFolder(dir, thread.meta.project_dir))
      ) {
        localRecent.push(thread.meta.project_dir);
      }
    }
    if (localProjects !== null) {
      for (const entry of localProjects) {
        if (!localRecent.some((dir) => sameFolder(dir, entry.dir))) localRecent.push(entry.dir);
      }
    }
    const ordered =
      localProjects === null
        ? localRecent.map((dir) => ({ dir, name: folderName(dir), gone: false, repository: null }))
        : recentOrder(localRecent, localProjects).map((entry) => ({
            ...entry,
            repository: projectIn(localProjects, entry.dir)?.repository ?? null,
          }));
    return localProjectsForRemote(ordered, remoteProjects, remoteLinks);
  })();

  return (
    <div className="panel folder-browser">
      {canNone && (
        <div className="panel-list folder-none">
          <Choice
            title={NO_PROJECT_CHOICE}
            detail={NO_PROJECT_DETAIL}
            selected={none}
            onClick={() => {
              chooseNoProject(machine.id);
              onClose();
            }}
          />
        </div>
      )}
      <p className="panel-title">On {machine.name}</p>
      <div className="panel-list">
        {remoteShown.map((folder) =>
          folder.gone ? (
            <MissingChoice key={folder.dir} project={{ dir: folder.dir, name: folder.name }} machine={machine.id} onRemove={onClose} />
          ) : (
            <Choice
              key={folder.dir}
              title={folder.name}
              detail={folder.dir}
              selected={folder.dir === machine.draft.project}
              onClick={() => {
                chooseProject(folder.dir, machine.id);
                onClose();
              }}
            />
          ),
        )}
        {remoteShown.length === 0 && <p className="panel-note">No projects on {machine.name} yet.</p>}
      </div>
      {showLocal && (
        <>
          <p className="panel-title">Projects on This PC</p>
          <div className="panel-list">
            {localShown.map((item) => (
              <Choice
                key={item.dir}
                title={item.name}
                detail={shortPath(item.dir, home)}
                selected={item.remoteDir !== null && item.remoteDir === machine.draft.project}
                trailing={
                  item.remoteDir !== null ? (
                    <span className="tag remote-ready-tag">on {machine.name}</span>
                  ) : (
                    <span className="tag remote-setup-tag">Set up…</span>
                  )
                }
                onClick={() => {
                  if (item.remoteDir !== null) {
                    chooseProject(item.remoteDir, machine.id);
                    onClose();
                  } else {
                    setView({ kind: "setup", localDir: item.dir });
                  }
                }}
              />
            ))}
          </div>
          <div className="remote-local-pick">
            <button
              type="button"
              className="link"
              onClick={() => {
                void askForFolder().then((folder) => {
                  if (folder === null) return;
                  const match = resolveRemoteMatch(
                    folder,
                    null,
                    projectIn(localProjects, folder),
                    remoteProjects,
                    remoteLinks,
                  );
                  if (match !== null) {
                    chooseProject(match.dir, machine.id);
                    onClose();
                  } else {
                    setView({ kind: "setup", localDir: folder });
                  }
                });
              }}
            >
              Choose a folder on This PC…
            </button>
          </div>
        </>
      )}
      <div className="panel-foot remote-projects-foot">
        <button type="button" className="link" onClick={() => setView({ kind: "browse" })}>
          Browse folders on {machine.name}…
        </button>
        {canFetch && (
          <button type="button" className="link" onClick={() => setView({ kind: "clone" })}>
            {CLONE_TITLE}
          </button>
        )}
        {canFetch && <FromGithubLink machine={machine.id} onClick={() => setView({ kind: "github" })} />}
      </div>
    </div>
  );
}

/**
 * The folders of another computer, to move around in and choose one. Left
 * alone it chooses where the next thread there works; given `onUse`, it
 * hands the folder chosen to that instead (and opens at `start`).
 */
export function FolderBrowser({
  machine,
  onClose,
  onUse,
  start,
  onBack,
  heading,
}: {
  machine: MachineState;
  onClose: () => void;
  onUse?: (path: string) => void;
  start?: string | null;
  onBack?: () => void;
  heading?: string;
}) {
  const threads = useStore((state) => state.threads);
  const homes = useStore((state) => state.home);
  // Getting a project there: only an engine that can, and never from a device that may only look.
  const canFetch = useStore((state) => can(state, "projects", machine.id) && state.connect?.rights !== "look");
  const canSend = useStore((state) => canSendTo(state, machine.id));
  const canNone = useStore((state) => can(state, NO_PROJECT_CAPABILITY, machine.id));
  const projectHere = useProjectHere();
  const projectHereName = useStore((state) => (projectHere === null ? "" : projectNameOf(state, projectHere, null)));
  const put = usePutOn();
  /** A clone under way on this computer, as this window follows it. */
  const clone = useStore((state) => (state.clone?.machine === machine.id ? state.clone : null));
  /** What the panel shows besides the folders: the clone form, or what putting/copying the project there leaves behind. */
  const [view, setView] = useState<"folders" | "clone" | "put-on" | "copy" | "github">("folders");
  /** A clone was started in this panel: its end chooses the folder here. */
  const startedHere = useRef(false);
  /** The folder that is listed; `null` until the first answer. */
  const [list, setList] = useState<FolderList | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  /** What is in the field: where the list is, until something else is typed. */
  const [typed, setTyped] = useState("");
  /** Only the newest question's answer counts. */
  const asked = useRef(0);

  const go = (path: string | null) => {
    const mine = ++asked.current;
    setLoading(true);
    setProblem(null);
    loadFolders(machine.id, path).then(
      (answer) => {
        if (asked.current !== mine) return;
        setList(answer);
        setTyped(answer.path);
        setLoading(false);
      },
      (err: unknown) => {
        if (asked.current !== mine) return;
        setProblem(err instanceof Error ? err.message : String(err));
        setLoading(false);
      },
    );
  };
  // It opens where the last thread there was started, else where that computer keeps its projects.
  useEffect(() => {
    go(start !== undefined ? start : machine.draft.project);
    // A clone that ended while nobody watched is over: what it showed goes. One still running is shown.
    const before = getState().clone;
    if (before?.machine === machine.id) {
      if (before.done !== null || before.problem !== null) closeClone();
      else startedHere.current = true;
    }
    // Only when it opens: moving around is `go`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [machine.id]);

  // A clone started here is done: its folder is the one chosen.
  const cloned = clone?.done ?? null;
  useEffect(() => {
    if (cloned === null || !startedHere.current) return;
    startedHere.current = false;
    // (For the next thread there the store has chosen it already.)
    if (onUse !== undefined) onUse(cloned);
    closeClone();
    setView("folders");
    onClose();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [cloned]);
  const started = () => {
    startedHere.current = true;
  };

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (typed.trim() !== "") go(typed.trim());
  };
  const use = (path: string) => {
    if (onUse !== undefined) onUse(path);
    else chooseProject(path, machine.id);
    onClose();
  };

  // Folders used there before: remembered ones first, then those of its threads
  // (not the folder of its own of a thread without a project).
  const recent = [...machine.recent];
  for (const [id, thread] of Object.entries(threads)) {
    if (homes[id] === machine.id && !hasNoProject(thread.meta) && !recent.includes(thread.meta.project_dir)) {
      recent.push(thread.meta.project_dir);
    }
  }
  /** Its projects, when its engine keeps them: their names, the pinned first, one whose folder is gone last and greyed. */
  const projects = useStore((state) => projectsOn(state, machine.id));
  const recentShown =
    projects === null ? recent.map((dir) => ({ dir, name: folderName(dir), gone: false, pinned: false })) : recentOrder(recent, projects);
  const folders = list?.folders ?? [];
  const roots = (list?.roots ?? []).filter((root) => root !== list?.path);
  // The next thread's folder there is chosen by the clone itself when nobody else asked for one.
  const forDraft = onUse === undefined;
  /** "No project folder" is offered for the next thread there, by an engine that can. */
  const offersNone = forDraft && canNone;
  const none = useStore((state) => draftFolderOn(state, machine.id).kind === "none");

  if (clone !== null && clone.done === null) {
    return (
      <div className="panel folder-browser">
        <CloneProgress />
      </div>
    );
  }
  if (view === "clone" && canFetch) {
    return (
      <div className="panel folder-browser">
        <CloneForm machine={machine} forDraft={forDraft} onStart={started} onBack={() => setView("folders")} />
      </div>
    );
  }
  if (view === "github" && canFetch) {
    return (
      <div className="panel folder-browser">
        <FromGithubPanel machine={machine.id} forDraft={forDraft} onStart={started} onChosen={use} onBack={() => setView("folders")} />
      </div>
    );
  }
  if (view === "put-on" && canFetch && put !== null) {
    return (
      <div className="panel folder-browser">
        <PutOnConfirm machine={machine} put={put} forDraft={forDraft} onStart={started} onBack={() => setView("folders")} />
      </div>
    );
  }
  if (view === "copy" && canSend && projectHere !== null) {
    return (
      <div className="panel folder-browser">
        <div className="clone-there">
          <CopyFromHere machine={machine} localDir={projectHere} forDraft={forDraft} onStart={started} primary />
          <div className="panel-foot clone-actions">
            <Button size="small" kind="quiet" onClick={() => setView("folders")}>
              Back
            </Button>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="panel folder-browser">
      {offersNone && (
        <div className="panel-list folder-none">
          <Choice
            title={NO_PROJECT_CHOICE}
            detail={NO_PROJECT_DETAIL}
            selected={none}
            onClick={() => {
              chooseNoProject(machine.id);
              onClose();
            }}
          />
        </div>
      )}
      <p className="panel-title">{heading ?? `A folder on ${machine.name}`}</p>
      <form className="folder-where" onSubmit={submit}>
        <input
          className="text-input"
          type="text"
          value={typed}
          spellCheck={false}
          autoComplete="off"
          autoFocus
          aria-label={`Folder on ${machine.name} (a path can be typed or pasted)`}
          placeholder="Type or paste a folder"
          onChange={(event) => setTyped(event.target.value)}
        />
        <Button size="small" type="submit" disabled={typed.trim() === "" || typed.trim() === list?.path}>
          Go
        </Button>
      </form>
      <div className="folder-moves">
        <Button
          size="small"
          kind="quiet"
          icon="up"
          disabled={loading || list === null || (list.parent ?? null) === null}
          onClick={() => list?.parent != null && go(list.parent)}
        >
          Up
        </Button>
        {roots.map((root) => (
          <Button key={root} size="small" kind="quiet" disabled={loading} title={`Go to ${root}`} onClick={() => go(root)}>
            <span className="mono">{root}</span>
          </Button>
        ))}
        {loading && <Spinner size={12} />}
      </div>
      {problem !== null && (
        <p className="panel-note folder-problem" role="alert">
          {problem}
        </p>
      )}
      <div className="panel-list folder-list" aria-label="Folders here">
        {canFetch && put !== null && <PutOnRow machine={machine} put={put} onClick={() => setView("put-on")} />}
        {put === null && canSend && projectHere !== null && (
          <Choice
            title={copyButton(projectHereName, machine.name, [])}
            detail={COPY_ROW_DETAIL}
            onClick={() => setView("copy")}
          />
        )}
        {list !== null &&
          folders.map((entry) => (
            <Choice
              key={entry.name}
              title={entry.name}
              trailing={entry.git === true ? <span className="tag folder-git">git project</span> : undefined}
              onClick={() => go(folderInside(list.path, entry.name))}
            />
          ))}
        {list !== null && folders.length === 0 && !loading && <p className="panel-note">No folders in here.</p>}
      </div>
      {recentShown.length > 0 && (
        <>
          <p className="panel-title">Used on {machine.name} before</p>
          <div className="panel-list">
            {recentShown.slice(0, 6).map((folder) =>
              folder.gone ? (
                <MissingChoice key={folder.dir} project={{ dir: folder.dir, name: folder.name }} machine={machine.id} onRemove={onClose} />
              ) : (
                <Choice
                  key={folder.dir}
                  title={folder.name}
                  detail={folder.dir}
                  selected={folder.dir === machine.draft.project}
                  onClick={() => use(folder.dir)}
                />
              ),
            )}
          </div>
        </>
      )}
      <div className="panel-foot folder-foot">
        {onBack !== undefined && (
          <Button size="small" kind="quiet" onClick={onBack}>
            Back
          </Button>
        )}
        {canFetch && (
          <Button size="small" kind="quiet" onClick={() => setView("clone")}>
            {CLONE_TITLE}
          </Button>
        )}
        {canFetch && <FromGithubLink machine={machine.id} button onClick={() => setView("github")} />}
        <Button kind="primary" size="small" disabled={list === null || loading} onClick={() => list !== null && use(list.path)}>
          Use this folder
        </Button>
      </div>
    </div>
  );
}

/** "From GitHub…", offered only while the computer has a GitHub account that can be used (asked for once the panel is open). */
function FromGithubLink({ machine, button = false, onClick }: { machine: string | null; button?: boolean; onClick: () => void }) {
  const usable = useUsableGithub(machine);
  if (usable.length === 0) return null;
  return button ? (
    <Button size="small" kind="quiet" onClick={onClick}>
      {FROM_GITHUB}
    </Button>
  ) : (
    <button type="button" className="link" onClick={onClick}>
      {FROM_GITHUB}
    </button>
  );
}

/**
 * The folders used before on a computer whose engine keeps projects: by the
 * project's name, the pinned first, a folder that is gone last (each part
 * in the order it was used).
 */
function recentOrder(
  recent: readonly string[],
  projects: readonly Project[],
): { dir: string; name: string; gone: boolean; pinned: boolean }[] {
  const shown = recent.map((dir) => {
    const project = projectIn(projects, dir);
    return {
      dir,
      name: project === undefined ? folderName(dir) : projectName(project),
      gone: project?.exists === false,
      pinned: project?.pinned === true,
    };
  });
  const rank = (entry: { gone: boolean; pinned: boolean }) => (entry.gone ? 2 : entry.pinned ? 0 : 1);
  return shown
    .map((entry, at) => ({ entry, at }))
    .sort((a, b) => rank(a.entry) - rank(b.entry) || a.at - b.at)
    .map(({ entry }) => entry);
}

/**
 * A project whose folder is gone, in a picker: greyed, not to be chosen,
 * with "Remove" (Octet's question first). `onRemove`: the picker closes.
 */
function MissingChoice({
  project,
  machine,
  onRemove,
}: {
  project: { dir: string; name: string | null };
  machine: string | null;
  onRemove: () => void;
}) {
  const change = useStore((state) => changesProjects(state, machine));
  return (
    <div className="choice choice-gone" title={`${FOLDER_NOT_FOUND}: ${project.dir}`} aria-disabled="true">
      <span className="choice-text">
        <span className="choice-title">{projectName(project)}</span>
        <span className="choice-detail choice-gone-detail">
          <Icon name="alert" size={12} />
          {FOLDER_NOT_FOUND}
        </span>
      </span>
      {change && (
        <Button
          size="small"
          kind="quiet"
          onClick={() => {
            onRemove();
            void askToRemoveProject(project.dir, machine);
          }}
        >
          Remove
        </Button>
      )}
    </div>
  );
}

/** Said in place of the folder choice when that computer's Octet cannot list its folders yet. */
export function FoldersNeedUpdate({ machine }: { machine: MachineState }) {
  const able = useStore((state) => can(state, "folders", machine.id));
  if (able) return null;
  return (
    <p className="composer-note" role="note">
      {needsUpdateForFolders(machine.name)}
    </p>
  );
}

// ───────────────────────── model ─────────────────────────

export function ModelPicker({
  target,
  profile,
  onTarget,
  onProfile,
  emptyLabel = "Choose model",
  machine = null,
}: {
  target: Target | null;
  profile: string | null;
  /** The other computer whose models and profiles are offered; `null`: this one's. */
  machine?: string | null;
  /** Called with the model instead of setting the thread's (or the next thread's). */
  onTarget?: (target: Target) => void;
  onProfile?: (alias: string) => void;
  /** What the control says while neither a model nor a profile is chosen. */
  emptyLabel?: string;
}) {
  const pickTarget = onTarget ?? chooseTarget;
  const pickProfile = onProfile ?? chooseProfile;
  const catalog = useStore((state) => catalogOf(state, machine));
  const profiles = useStore((state) => profilesOf(state, machine));
  const programs = useStore((state) => state.info?.providers);
  const [tab, setTab] = useState<string | null>(null);
  const shownTab = tab ?? (profile !== null ? "profiles" : (target?.provider ?? catalog[0]?.provider ?? "profiles"));
  const provider = catalog.find((entry) => entry.provider === shownTab);
  const current =
    profile === null && target !== null && provider?.provider === target.provider
      ? provider.models.find((model) => model.id === target.model)
      : undefined;

  const label =
    profile !== null
      ? target !== null
        ? `${profile} · ${modelName(catalog, target)}`
        : profile
      : target !== null
        ? targetLabel(catalog, target)
        : emptyLabel;

  return (
    <Popover
      width={400}
      button={({ open, toggle }) => (
        <Pill
          icon={profile !== null ? "layers" : "model"}
          label={label}
          title={profile !== null ? `Model Profile “${profile}”` : "Model"}
          open={open}
          onClick={() => {
            setTab(null);
            toggle();
          }}
        />
      )}
    >
      {(close) => (
        <div className="panel">
          <div className="tabs" role="tablist">
            {catalog.map((entry) => (
              <button
                key={entry.provider}
                type="button"
                role="tab"
                aria-selected={shownTab === entry.provider}
                className={`tab ${shownTab === entry.provider ? "tab-selected" : ""}`}
                onClick={() => setTab(entry.provider)}
              >
                {entry.name}
              </button>
            ))}
            <button
              type="button"
              role="tab"
              aria-selected={shownTab === "profiles"}
              className={`tab ${shownTab === "profiles" ? "tab-selected" : ""}`}
              onClick={() => setTab("profiles")}
            >
              Profiles
            </button>
          </div>

          {provider && (
            <>
              {isUntried(programs, provider.provider) && (
                <p className="panel-title panel-heading">
                  {provider.name}
                  <span
                    className="tag tag-quiet"
                    role="note"
                    tabIndex={0}
                    title={`${UNTRIED_TAG}. ${UNTRIED_ABOUT}`}
                    aria-label={`${UNTRIED_TAG}. ${UNTRIED_ABOUT}`}
                  >
                    {UNTRIED_BADGE}
                  </span>
                </p>
              )}
              <div className="panel-list">
                {provider.models.map((model) => (
                  <Choice
                    key={model.id}
                    title={model.name}
                    detail={
                      model.description ||
                      (isProgramsChoice(provider, model.id)
                        ? PROGRAMS_CHOICE.charAt(0).toUpperCase() + PROGRAMS_CHOICE.slice(1)
                        : undefined)
                    }
                    selected={current?.id === model.id}
                    onClick={() => pickTarget(withModel(provider.provider, model, target))}
                  />
                ))}
              </div>
              {current && target && (current.efforts.length > 0 || current.options.length > 0) && (
                <div className="panel-extra">
                  {current.efforts.length > 0 && (
                    <div className="field-row">
                      <span className="field-name">Effort</span>
                      <div className="segments">
                        {current.efforts.map((effort) => (
                          <button
                            key={effort}
                            type="button"
                            className={`segment ${target.effort === effort ? "segment-selected" : ""}`}
                            onClick={() => pickTarget({ ...target, effort })}
                          >
                            {effort}
                          </button>
                        ))}
                      </div>
                    </div>
                  )}
                  {current.options.map((option) => {
                    const on = target.options?.[option.key] === true;
                    return (
                      <div className="field-row" key={option.key} title={option.description}>
                        <span className="field-name">{option.label}</span>
                        <Switch
                          label={option.label}
                          checked={on}
                          onChange={(checked) => {
                            const options = { ...(target.options ?? {}) };
                            if (checked) options[option.key] = true;
                            else delete options[option.key];
                            pickTarget({ ...target, options });
                          }}
                        />
                      </div>
                    );
                  })}
                </div>
              )}
            </>
          )}

          {shownTab === "profiles" && (
            <>
              <div className="panel-list">
                {profiles.map((entry) => (
                  <Choice
                    key={entry.alias}
                    title={entry.alias}
                    detail={profileSummary(catalog, entry)}
                    selected={profile === entry.alias}
                    onClick={() => {
                      pickProfile(entry.alias);
                      close();
                    }}
                  />
                ))}
                {profiles.length === 0 && <p className="panel-note">No profiles yet</p>}
              </div>
              {/* Settings are this computer's: another computer's profiles are changed there. */}
              {machine === null && (
                <div className="panel-foot">
                  <button
                    type="button"
                    className="link"
                    title={PROFILE_ABOUT}
                    onClick={() => {
                      close();
                      openSettings("profiles");
                    }}
                  >
                    {profiles.length === 0 ? "Create a profile…" : "Edit profiles…"}
                  </button>
                </div>
              )}
            </>
          )}

          {catalog.length === 0 && shownTab !== "profiles" && (
            <p className="panel-note">
              {machine === null
                ? "Connect an account first: its models are listed here."
                : "No account is connected on that computer yet. Sign in there first: its models are listed here then."}
            </p>
          )}
        </div>
      )}
    </Popover>
  );
}

// ───────────────────────── where the thread works ─────────────────────────

/** For the next new thread: the project folder itself, or a copy of it. */
export function IsolationPicker({
  isolation,
  onChoose,
  autoAbout,
}: {
  isolation: Isolation;
  /** Called with the choice instead of setting the next thread's. */
  onChoose?: (isolation: Isolation) => void;
  /** What "Decide for me" means here, when it is not what it means for a thread. */
  autoAbout?: string;
}) {
  const current = ISOLATIONS.find((entry) => entry.isolation === isolation) ?? ISOLATIONS[0]!;
  return (
    <Popover
      width={480}
      button={({ open, toggle }) => (
        <Pill
          icon="branch"
          label={isolation === "auto" ? "Works in: decide for me" : `Works in: ${current.label.toLowerCase()}`}
          title={onChoose ? "Where it makes its changes" : "Where this thread makes its changes"}
          open={open}
          onClick={toggle}
        />
      )}
    >
      {(close) => (
        <div className="panel">
          <p className="panel-title">Works in</p>
          <div className="panel-list">
            {ISOLATIONS.map((entry) => (
              <Choice
                key={entry.isolation}
                title={entry.label}
                detail={entry.isolation === "auto" && autoAbout !== undefined ? autoAbout : entry.about}
                selected={entry.isolation === isolation}
                onClick={() => {
                  (onChoose ?? chooseIsolation)(entry.isolation);
                  close();
                }}
              />
            ))}
          </div>
        </div>
      )}
    </Popover>
  );
}

// ───────────────────────── permission ─────────────────────────

export function PermissionPicker({
  mode,
  readOnly,
  onChoose,
}: {
  mode: PermissionMode;
  readOnly?: boolean;
  /** Called with the choice instead of setting the thread's (or the next thread's). */
  onChoose?: (mode: PermissionMode) => void;
}) {
  return (
    <Popover
      width={340}
      button={({ open, toggle }) => (
        <Pill
          icon="shield"
          label={readOnly ? "Read-only" : permissionLabel(mode)}
          title="What the AI may do without asking"
          open={open}
          onClick={toggle}
          warn={mode === "full_auto" && !readOnly}
        />
      )}
    >
      {(close) => (
        <div className="panel">
          <p className="panel-title">Permissions</p>
          {readOnly && <p className="panel-note">This agent can only read; it cannot change files.</p>}
          <div className="panel-list">
            {PERMISSIONS.map((entry) => (
              <Choice
                key={entry.mode}
                title={entry.label}
                detail={entry.about}
                selected={entry.mode === mode}
                onClick={() => {
                  (onChoose ?? choosePermission)(entry.mode);
                  close();
                }}
              />
            ))}
          </div>
        </div>
      )}
    </Popover>
  );
}
