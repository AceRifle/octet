// Getting a project onto another computer, inside its folder browser:
// cloning it there from an address, or putting the project of this window
// there. That computer fetches the project itself; what git says while it
// works shows here, and the new folder is chosen when it is done.

import { useEffect, useId, useState, type FormEvent } from "react";

import { folderName, shortPath } from "../lib/format";
import { whoOf } from "../lib/github";
import type { MachineState } from "../lib/machines";
import { atTheComputer } from "../lib/phone";
import { projectIn } from "../lib/projectpages";
import {
  branchOf,
  canPutOn,
  CLONE_TITLE,
  cloneAddressFor,
  cloneLead,
  leftBehind,
  matchingGithubAccounts,
  putOnLead,
  putOnWords,
  resolveRemoteMatch,
  SETUP_ABOUT,
  setupLine,
} from "../lib/projects";
import {
  allowSetup,
  can,
  chooseProject,
  closeClone,
  loadOrigin,
  openProject,
  projectNameOf,
  projectsOn,
  pushLocalForRemote,
  remoteLinksOf,
  startClone,
  stopAllowingSetup,
  stopClone,
  useStore,
} from "../lib/store";
import type { Origin } from "../lib/types";
import { useUsableGithub } from "./FromGithub";
import { Button, Choice, Icon, IconButton, Spinner } from "./ui";

/** The project of this window on this computer: the thread on screen's, else the next new thread's. */
function useProjectHere(): string | null {
  return useStore((state) => {
    const selected = state.selected;
    if (selected !== null && !(selected in state.home)) {
      const thread = state.threads[selected];
      // (A thread's own empty folder is not a project to put anywhere.)
      if (thread !== undefined) return thread.meta.no_project === true ? null : thread.meta.project_dir;
    }
    return state.draft.project;
  });
}

/**
 * The project of this window, when it can be put on another computer (it has
 * an address to fetch it from); `null` otherwise, or while that is not known.
 */
export function usePutOn(): { project: string; origin: Origin & { address: string } } | null {
  const project = useProjectHere();
  const able = useStore((state) => state.capabilities?.includes("projects") === true);
  const [found, setFound] = useState<{ project: string; origin: Origin | null } | null>(null);
  useEffect(() => {
    if (project === null || !able) return;
    let current = true;
    void loadOrigin(project).then((origin) => current && setFound({ project, origin }));
    return () => {
      current = false;
    };
  }, [project, able]);
  if (project === null || found?.project !== project || !canPutOn(found.origin)) return null;
  return { project, origin: found.origin };
}

/** The first row of the list: "Put octet on Server — from …, branch main". */
export function PutOnRow({
  machine,
  put,
  onClick,
}: {
  machine: MachineState;
  put: { project: string; origin: Origin & { address: string } };
  onClick: () => void;
}) {
  const words = putOnWords(folderName(put.project), machine.name, put.origin);
  return <Choice title={words.title} detail={words.detail} onClick={onClick} />;
}

/** Said before putting the project there: what will not be there, optional GitHub account, then the start. */
export function PutOnConfirm({
  machine,
  put,
  forDraft,
  onStart,
  onBack,
}: {
  machine: MachineState;
  put: { project: string; origin: Origin & { address: string } };
  forDraft: boolean;
  /** Called as it starts. */
  onStart: () => void;
  onBack: () => void;
}) {
  const words = putOnWords(folderName(put.project), machine.name, put.origin);
  const branch = (put.origin.branch ?? "").trim();
  const githubAccounts = useUsableGithub(machine.id);
  const matching = matchingGithubAccounts(put.origin.address, githubAccounts);
  const [chosenAccount, setChosenAccount] = useState<string>("");
  const account = matching.find((entry) => entry.id === chosenAccount) ?? matching[0] ?? null;
  const [pushing, setPushing] = useState(false);
  const [pushProblem, setPushProblem] = useState<string | null>(null);
  const id = useId();

  const launch = (pushFirst: boolean) => {
    setPushProblem(null);
    const goClone = () => {
      onStart();
      const address = cloneAddressFor(put.origin.address, account);
      void startClone(machine.id, address, branch === "" ? null : branch, forDraft, account?.id ?? null, put.project);
    };
    if (!pushFirst) {
      goClone();
      return;
    }
    setPushing(true);
    void pushLocalForRemote(put.project).then((err) => {
      setPushing(false);
      if (err !== null) {
        setPushProblem(err);
        return;
      }
      goClone();
    });
  };

  return (
    <div className="clone-there">
      <p className="panel-title">{words.title}</p>
      <p className="panel-note clone-from">{words.detail}</p>
      <p className="panel-note">{putOnLead(machine.name)}</p>
      <ul className="clone-left-behind">
        {leftBehind(put.origin).map((line) => (
          <li key={line}>{line}</li>
        ))}
      </ul>
      {matching.length > 1 && (
        <>
          <label className="field-label" htmlFor={`${id}-gh`}>
            GitHub account on {machine.name}
          </label>
          <select
            id={`${id}-gh`}
            className="select"
            value={account?.id ?? ""}
            disabled={pushing}
            onChange={(event) => setChosenAccount(event.target.value)}
          >
            {matching.map((entry) => (
              <option key={entry.id} value={entry.id}>
                {`${entry.label}${whoOf(entry.login, entry.host) ? ` (${whoOf(entry.login, entry.host)})` : ""}`}
              </option>
            ))}
          </select>
        </>
      )}
      {matching.length === 1 && (
        <p className="panel-note">
          Uses {machine.name}&apos;s GitHub account: {matching[0]!.label}
          {whoOf(matching[0]!.login, matching[0]!.host) ? ` (${whoOf(matching[0]!.login, matching[0]!.host)})` : ""}.
        </p>
      )}
      {pushProblem !== null && (
        <p className="panel-note folder-problem" role="alert">
          {pushProblem}
        </p>
      )}
      <div className="panel-foot clone-actions">
        <Button size="small" kind="quiet" disabled={pushing} onClick={onBack}>
          Back
        </Button>
        {put.origin.unpushed === true && (
          <Button size="small" disabled={pushing} onClick={() => launch(false)}>
            Put without pushing
          </Button>
        )}
        <Button kind="primary" size="small" disabled={pushing} onClick={() => launch(put.origin.unpushed === true)}>
          {pushing ? "Pushing…" : put.origin.unpushed === true ? `Push & put on ${machine.name}` : words.title}
        </Button>
      </div>
    </div>
  );
}

/** "Clone from an address…": the address, and a branch if it is not the project's own. */
export function CloneForm({
  machine,
  forDraft,
  onStart,
  onBack,
}: {
  machine: MachineState;
  forDraft: boolean;
  /** Called as it starts. */
  onStart: () => void;
  onBack: () => void;
}) {
  const [address, setAddress] = useState("");
  const [branch, setBranch] = useState("");
  const id = useId();
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (address.trim() === "") return;
    onStart();
    void startClone(machine.id, address, branchOf(branch), forDraft);
  };
  return (
    <form className="clone-there" onSubmit={submit} noValidate>
      <p className="panel-title">{CLONE_TITLE.replace("…", "")}</p>
      <p className="panel-note">{cloneLead(machine.name)}</p>
      <label className="field-label" htmlFor={`${id}-address`}>
        The project's address
      </label>
      <input
        id={`${id}-address`}
        className="text-input"
        type="text"
        value={address}
        spellCheck={false}
        autoComplete="off"
        autoFocus
        placeholder="https://github.com/you/project.git"
        onChange={(event) => setAddress(event.target.value)}
      />
      <label className="field-label" htmlFor={`${id}-branch`}>
        Branch (left empty: the project's own)
      </label>
      <input
        id={`${id}-branch`}
        className="text-input"
        type="text"
        value={branch}
        spellCheck={false}
        autoComplete="off"
        placeholder="main"
        onChange={(event) => setBranch(event.target.value)}
      />
      <div className="panel-foot clone-actions">
        <Button size="small" kind="quiet" onClick={onBack}>
          Back
        </Button>
        <Button kind="primary" size="small" type="submit" disabled={address.trim() === ""}>
          Clone
        </Button>
      </div>
    </form>
  );
}

/** A clone under way on that computer: what git says, and Stop; or why it did not work. */
export function CloneProgress() {
  const flow = useStore((state) => state.clone);
  if (flow === null) return null;
  const over = flow.problem !== null;
  return (
    <div className="clone-there">
      <p className="panel-title">
        {over ? `${flow.name} did not fetch the project` : `${flow.name} is fetching the project`}
      </p>
      <p className="panel-note clone-from mono" title={flow.address}>
        {flow.address}
        {flow.branch !== null && ` (branch ${flow.branch})`}
      </p>
      {flow.said.length > 0 && (
        <ul className="clone-said" aria-label={`What ${flow.name} says`}>
          {flow.said.map((line, index) => (
            <li key={index}>{line}</li>
          ))}
        </ul>
      )}
      {over ? (
        <p className="panel-note folder-problem" role="alert">
          {flow.problem}
        </p>
      ) : (
        <p className="panel-note clone-status" role="status">
          <Spinner size={12} /> {flow.stopping ? "Stopping…" : flow.id === null ? `Asking ${flow.name}…` : "Working…"}
        </p>
      )}
      <div className="panel-foot clone-actions">
        {over ? (
          <Button size="small" onClick={closeClone}>
            Back
          </Button>
        ) : (
          <Button size="small" kind="danger" disabled={flow.stopping} onClick={stopClone}>
            Stop
          </Button>
        )}
      </div>
    </div>
  );
}

/**
 * Inline one-time setup flow for a local PC project that is not yet on a
 * remote computer: offers cloning it onto that computer (or pushing & cloning
 * when there are unpushed commits), or linking an existing folder there.
 */
export function LocalProjectSetup({
  machine,
  localDir,
  onStartClone,
  onPickExisting,
  onClose,
  onBack,
}: {
  machine: MachineState;
  localDir: string;
  onStartClone: () => void;
  onPickExisting: () => void;
  onClose: () => void;
  onBack: () => void;
}) {
  const home = useStore((state) => state.info?.home ?? null);
  const name = useStore((state) => projectNameOf(state, localDir, null));
  const canOrigin = useStore((state) => state.capabilities?.includes("projects") === true);
  const canFetch = useStore((state) => can(state, "projects", machine.id) && state.connect?.rights !== "look");
  const githubAccounts = useUsableGithub(machine.id);
  const [found, setFound] = useState<{ project: string; origin: Origin | null } | null>(null);
  const [chosenAccount, setChosenAccount] = useState<string>("");
  const [pushing, setPushing] = useState(false);
  const [pushProblem, setPushProblem] = useState<string | null>(null);
  const id = useId();

  useEffect(() => {
    if (!canOrigin) return;
    let current = true;
    void loadOrigin(localDir).then((origin) => current && setFound({ project: localDir, origin }));
    return () => {
      current = false;
    };
  }, [localDir, canOrigin]);

  const checking = canOrigin && found?.project !== localDir;
  const origin = found?.project === localDir ? found.origin : null;
  const hasRemote = canFetch && canPutOn(origin);
  const matching = hasRemote ? matchingGithubAccounts(origin.address, githubAccounts) : [];
  const account = matching.find((entry) => entry.id === chosenAccount) ?? matching[0] ?? null;
  const branch = (origin?.branch ?? "").trim();

  const launch = (pushFirst: boolean) => {
    if (!hasRemote) return;
    setPushProblem(null);
    const goClone = () => {
      onStartClone();
      const address = cloneAddressFor(origin.address, account);
      void startClone(machine.id, address, branch === "" ? null : branch, true, account?.id ?? null, localDir);
    };
    if (!pushFirst) {
      goClone();
      return;
    }
    setPushing(true);
    void pushLocalForRemote(localDir).then((err) => {
      setPushing(false);
      if (err !== null) {
        setPushProblem(err);
        return;
      }
      goClone();
    });
  };

  return (
    <div className="clone-there local-setup">
      <p className="panel-title">
        Set up {name} on {machine.name}
      </p>
      <p className="panel-note clone-from" title={localDir}>
        {shortPath(localDir, home)}
      </p>
      {checking ? (
        <p className="panel-note clone-status" role="status">
          <Spinner size={12} /> Checking folder…
        </p>
      ) : hasRemote ? (
        <>
          <p className="panel-note clone-from" title={origin.address}>
            {branch === "" ? `from ${origin.address}` : `from ${origin.address}, branch ${branch}`}
          </p>
          <p className="panel-note">{putOnLead(machine.name)}</p>
          <ul className="clone-left-behind">
            {leftBehind(origin).map((line) => (
              <li key={line}>{line}</li>
            ))}
          </ul>
          {matching.length > 1 && (
            <>
              <label className="field-label" htmlFor={`${id}-gh`}>
                GitHub account on {machine.name}
              </label>
              <select
                id={`${id}-gh`}
                className="select"
                value={account?.id ?? ""}
                disabled={pushing}
                onChange={(event) => setChosenAccount(event.target.value)}
              >
                {matching.map((entry) => (
                  <option key={entry.id} value={entry.id}>
                    {`${entry.label}${whoOf(entry.login, entry.host) ? ` (${whoOf(entry.login, entry.host)})` : ""}`}
                  </option>
                ))}
              </select>
            </>
          )}
          {matching.length === 1 && (
            <p className="panel-note">
              Uses {machine.name}&apos;s GitHub account: {matching[0]!.label}
              {whoOf(matching[0]!.login, matching[0]!.host) ? ` (${whoOf(matching[0]!.login, matching[0]!.host)})` : ""}.
            </p>
          )}
          {pushProblem !== null && (
            <p className="panel-note folder-problem" role="alert">
              {pushProblem}
            </p>
          )}
          <div className="local-setup-primary">
            {origin.unpushed === true ? (
              <>
                <Button kind="primary" size="small" disabled={pushing} onClick={() => launch(true)}>
                  {pushing ? (
                    <>
                      <Spinner size={11} /> Pushing…
                    </>
                  ) : (
                    `Push & clone on ${machine.name}`
                  )}
                </Button>
                <Button size="small" disabled={pushing} onClick={() => launch(false)}>
                  Clone without pushing
                </Button>
              </>
            ) : (
              <Button kind="primary" size="small" disabled={pushing} onClick={() => launch(false)}>
                Clone on {machine.name}
              </Button>
            )}
          </div>
        </>
      ) : (
        <>
          <p className="panel-note">
            {name} is not connected to a Git remote yet, so {machine.name} cannot clone it automatically. You can link
            an existing folder on {machine.name}, or connect a GitHub repository in Project settings.
          </p>
          {atTheComputer() && (
            <div className="local-setup-primary">
              <Button
                size="small"
                onClick={() => {
                  onClose();
                  openProject(localDir, null);
                }}
              >
                Project settings…
              </Button>
            </div>
          )}
        </>
      )}
      <div className="local-setup-alt">
        <button type="button" className="link" disabled={pushing} onClick={onPickExisting}>
          Use an existing folder on {machine.name}…
        </button>
      </div>
      <div className="panel-foot clone-actions">
        <Button size="small" kind="quiet" disabled={pushing} onClick={onBack}>
          Back
        </Button>
      </div>
    </div>
  );
}

/**
 * Over a new thread on a remote computer (Connect server): when the user has a
 * local project open on this PC that is not yet selected on that remote
 * computer, offers a 1-click path to use its existing copy there, put/push it
 * there (authenticating with the remote computer's GitHub account), or open
 * Project settings to connect a Git remote if it has none yet.
 */
export function LocalProjectOnRemoteBanner({ machine }: { machine: MachineState }) {
  const localDir = useStore((state) => state.draft.project);
  const localProjects = useStore((state) => projectsOn(state, null));
  const remoteProjects = useStore((state) => projectsOn(state, machine.id));
  const remoteLinks = useStore((state) => remoteLinksOf(state, machine.id));
  const canOrigin = useStore((state) => state.capabilities?.includes("projects") === true);
  const canFetch = useStore((state) => can(state, "projects", machine.id) && state.connect?.rights !== "look");
  const githubAccounts = useUsableGithub(machine.id);
  const clone = useStore((state) => (state.clone?.machine === machine.id ? state.clone : null));
  const [found, setFound] = useState<{ project: string; origin: Origin | null } | null>(null);
  const [dismissed, setDismissed] = useState<string | null>(null);
  const [pushing, setPushing] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);

  useEffect(() => {
    if (localDir === null || !canOrigin) return;
    let current = true;
    void loadOrigin(localDir).then((origin) => current && setFound({ project: localDir, origin }));
    return () => {
      current = false;
    };
  }, [localDir, canOrigin]);

  // Show active clone progress or failure right above the composer.
  if (clone !== null && clone.done === null) {
    return (
      <div className="composer-note remote-project-banner">
        <CloneProgress />
      </div>
    );
  }

  if (localDir === null || machine.draft.noProject) return null;
  const dismissKey = `${machine.id}\n${localDir}`;
  if (dismissed === dismissKey) return null;

  const origin = found?.project === localDir ? found.origin : null;
  const localProject = projectIn(localProjects, localDir);
  const match = resolveRemoteMatch(localDir, origin, localProject, remoteProjects, remoteLinks);
  const name = folderName(localDir);

  // Already selected the matching folder on the remote server.
  if (match !== null && machine.draft.project === match.dir) return null;

  // Case A: A copy of this local project already exists on the remote server.
  if (match !== null) {
    return (
      <div className="composer-note setup-line remote-project-line" role="status">
        <Icon name="folder" size={14} />
        <span className="setup-text">
          <strong>{name}</strong> is already on {machine.name} (<span className="mono">{match.dir}</span>).
        </span>
        <Button size="small" kind="primary" onClick={() => chooseProject(match.dir, machine.id)}>
          Use on {machine.name}
        </Button>
        <IconButton icon="x" size={12} label="Dismiss" onClick={() => setDismissed(dismissKey)} />
      </div>
    );
  }

  // Don't nag if the user already explicitly chose another folder on the remote server.
  if (machine.draft.project !== null) return null;

  // Still checking the local folder's Git origin.
  if (canOrigin && found?.project !== localDir) return null;

  // Case B: Local project has a Git remote and the server can clone it.
  if (canFetch && canPutOn(origin)) {
    const account = matchingGithubAccounts(origin.address, githubAccounts)[0] ?? null;
    const branch = (origin.branch ?? "").trim();
    const warnings: string[] = [];
    if (origin.unpushed === true) warnings.push("unpushed commits");
    if (origin.changes === true) warnings.push("uncommitted changes");

    const runPut = (pushFirst: boolean) => {
      setProblem(null);
      const goClone = () => {
        const address = cloneAddressFor(origin.address, account);
        void startClone(machine.id, address, branch === "" ? null : branch, true, account?.id ?? null, localDir);
      };
      if (!pushFirst) {
        goClone();
        return;
      }
      setPushing(true);
      void pushLocalForRemote(localDir).then((err) => {
        setPushing(false);
        if (err !== null) {
          setProblem(err);
          return;
        }
        goClone();
      });
    };

    return (
      <div className="composer-note setup-line remote-project-line" role="status">
        <Icon name="git-branch" size={14} />
        <span className="setup-text">
          <strong>{name}</strong> is on this PC
          {branch !== "" && (
            <>
              {" "}
              (branch <code className="mono">{branch}</code>)
            </>
          )}
          .
          {warnings.length > 0 && (
            <span className="setup-about"> Local {warnings.join(" and ")} stay behind unless pushed first.</span>
          )}
          {problem !== null && <span className="remote-project-error"> {problem}</span>}
        </span>
        {origin.unpushed === true && (
          <Button size="small" kind="primary" disabled={pushing} onClick={() => runPut(true)}>
            {pushing ? (
              <>
                <Spinner size={11} /> Pushing…
              </>
            ) : (
              `Push & put on ${machine.name}`
            )}
          </Button>
        )}
        <Button
          size="small"
          kind={origin.unpushed === true ? "quiet" : "primary"}
          disabled={pushing}
          onClick={() => runPut(false)}
        >
          Put on {machine.name}
        </Button>
        <IconButton icon="x" size={12} label="Dismiss" onClick={() => setDismissed(dismissKey)} />
      </div>
    );
  }

  // Case C: Local project has no Git remote yet — point straight to Project settings to connect/create one on GitHub.
  if (canFetch) {
    return (
      <div className="composer-note setup-line remote-project-line" role="status">
        <Icon name="folder" size={14} />
        <span className="setup-text">
          <strong>{name}</strong> is only on this PC (no Git remote yet).
          <span className="setup-about">
            {" "}
            Connect or create a GitHub repository to work on it on {machine.name}, or choose a folder there.
          </span>
        </span>
        <Button size="small" onClick={() => openProject(localDir, null)}>
          Project settings
        </Button>
        <IconButton icon="x" size={12} label="Dismiss" onClick={() => setDismissed(dismissKey)} />
      </div>
    );
  }

  return null;
}

/**
 * Over a new thread of this computer: the project's set-up command (in its
 * own file), with Allow, or Stop allowing once exactly that command is
 * allowed. It runs in each new copy of the project, before the AI starts.
 */
export function SetupLine({ project }: { project: string }) {
  const trusted = useStore((state) => state.settings?.trusted_setup);
  const able = useStore((state) => state.capabilities?.includes("projects") === true && state.settings !== null);
  const [found, setFound] = useState<{ project: string; origin: Origin | null } | null>(null);
  useEffect(() => {
    if (!able) return;
    let current = true;
    void loadOrigin(project).then((origin) => current && setFound({ project, origin }));
    return () => {
      current = false;
    };
  }, [project, able]);
  const line = found?.project === project ? setupLine(found.origin, trusted) : null;
  if (!able || line === null) return null;
  return (
    <div className="composer-note setup-line">
      <span className="setup-text">
        {line.allowed ? "Set-up command, allowed:" : "This project has a set-up command:"} <code>{line.command}</code>
        <span className="setup-about">{SETUP_ABOUT}</span>
      </span>
      {line.allowed ? (
        <Button size="small" kind="quiet" onClick={() => stopAllowingSetup(line.root)}>
          Stop allowing
        </Button>
      ) : (
        <Button size="small" onClick={() => allowSetup(line.root, line.command)}>
          Allow
        </Button>
      )}
    </div>
  );
}
