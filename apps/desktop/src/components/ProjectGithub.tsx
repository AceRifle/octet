// A project's page, under its Folder (capability `github_accounts`, and only
// for a folder that is a git repository): "Repository", its repository on
// GitHub as a link with how it is known, or Connect… and Create on GitHub…
// when there is none; and "GitHub account", the account git and gh act as
// for it. T3 Code's project settings rows (ProjectSettingsPanel.tsx) and its
// account picker (SourceControlAccountSettings.tsx), MIT, see
// THIRD-PARTY-NOTICES.md, in Octet's words. A device that may only look sees
// the rows and no controls.

import { useEffect, useId, useRef, useState, type FormEvent, type KeyboardEvent, type MouseEvent } from "react";

import { folderName } from "../lib/format";
import { isImeEvent } from "../lib/ime";
import {
  accountChoices,
  ADD_IN_SETTINGS,
  CHANGE,
  COMPUTERS_OWN,
  CONNECT,
  CREATE,
  defaultRepositoryName,
  GITHUB_ACCOUNT,
  NO_REPOSITORY,
  NOT_USABLE,
  OVER_SSH,
  OVER_SSH_TITLE,
  PRIVATE,
  REPOSITORY,
  repositoryLine,
  usableAccounts,
  whoOf,
} from "../lib/github";
import type { Project } from "../lib/projectpages";
import { inGit } from "../lib/projectwork";
import { ACCOUNTS, settingTarget } from "../lib/settingstexts";
import { showMenu } from "../lib/showmenu";
import {
  connectRepository,
  createRepository,
  githubAccountsOf,
  hasGithub,
  loadGithubAccounts,
  openLink,
  projectWorkOf,
  revealSetting,
  setProjectGithubAccount,
  useStore,
} from "../lib/store";
import type { GithubAccount } from "../lib/types";
import { Button, Icon, IconButton, Spinner, Switch } from "./ui";

type Form = "connect" | "change" | "create";

/** The two rows, inside the project's card; nothing outside git, or with an engine from before GitHub accounts. */
export function RepositoryRows({ project, machine, change }: { project: Project; machine: string | null; change: boolean }) {
  const capable = useStore((state) => hasGithub(state, machine));
  const capabilities = useStore((state) => (machine === null ? state.capabilities : (state.machines[machine]?.capabilities ?? null)));
  useEffect(() => {
    if (capable) void loadGithubAccounts(machine);
  }, [capable, machine, capabilities]);
  const work = useStore((state) => projectWorkOf(state, project.dir, machine));
  const accounts = useStore((state) => githubAccountsOf(state, machine));
  const [form, setForm] = useState<Form | null>(null);
  if (!capable || !project.exists) return null;
  // (Its engine says whether the folder is in git with the project's work.)
  const git = project.repository != null || (work !== undefined && inGit(work));
  if (!git) return null;
  const line = repositoryLine(project);
  const toggle = (which: Form) => setForm(form === which ? null : which);
  const menu = (event: MouseEvent<HTMLButtonElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    void showMenu({
      entries: [{ id: "change", label: CHANGE }],
      at: { x: rect.right, y: rect.bottom },
      atPointer: false,
      byKey: event.detail === 0,
      onChoose: () => setForm("change"),
    });
  };

  return (
    <>
      <div className="setting project-repo">
        <div className="setting-text">
          <p className="setting-title">{REPOSITORY}</p>
          {line === null ? (
            <p className="setting-about">{NO_REPOSITORY}</p>
          ) : (
            <p className="setting-about project-repo-line">
              <button type="button" className="link project-repo-link" title={line.url} onClick={() => void openLink(line.url)}>
                {line.name}
              </button>
              <span className="project-repo-how">{line.how}</span>
              {line.overSsh && (
                <span className="project-repo-how project-repo-ssh" title={OVER_SSH_TITLE}>
                  {OVER_SSH}
                </span>
              )}
            </p>
          )}
        </div>
        {change && line === null && (
          <div className="setting-control project-repo-buttons">
            <Button size="small" aria-expanded={form === "connect"} onClick={() => toggle("connect")}>
              {CONNECT}
            </Button>
            <Button size="small" aria-expanded={form === "create"} onClick={() => toggle("create")}>
              {CREATE}
            </Button>
          </div>
        )}
        {change && line !== null && line.setHere && (
          <div className="setting-control">
            <IconButton icon="ellipsis" size={16} label="Repository actions" onClick={menu} />
          </div>
        )}
      </div>
      {(form === "connect" || form === "change") && (
        <ConnectForm
          dir={project.dir}
          machine={machine}
          start={form === "change" ? (line?.name ?? "") : ""}
          onClose={() => setForm(null)}
        />
      )}
      {form === "create" && <CreateForm project={project} machine={machine} accounts={accounts} onClose={() => setForm(null)} />}
      <AccountRow project={project} machine={machine} accounts={accounts} change={change} />
    </>
  );
}

/** Escape closes a form of the page, not the page. */
function escapeCloses(close: () => void, busy: boolean) {
  return (event: KeyboardEvent) => {
    if (isImeEvent(event) || event.key !== "Escape") return;
    event.stopPropagation();
    if (!busy) close();
  };
}

/** Connect… (and Change…): the repository as `owner/name`; the engine's refusals under it. */
export function ConnectForm({ dir, machine, start, onClose }: { dir: string; machine: string | null; start: string; onClose: () => void }) {
  const [typed, setTyped] = useState(start);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const id = useId();
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy || typed.trim() === "") return;
    setBusy(true);
    setProblem(null);
    const failure = await connectRepository(dir, machine, typed);
    setBusy(false);
    if (failure !== null) setProblem(failure);
    else onClose();
  };
  return (
    <form className="project-repo-form" onSubmit={(event) => void submit(event)} onKeyDown={escapeCloses(onClose, busy)} noValidate>
      <label className="field-label" htmlFor={`${id}-repo`}>
        Repository on GitHub
      </label>
      <div className="project-repo-form-row">
        <input
          id={`${id}-repo`}
          className="text-input mono"
          type="text"
          value={typed}
          readOnly={busy}
          autoFocus
          spellCheck={false}
          autoComplete="off"
          placeholder="owner/name"
          onChange={(event) => {
            setTyped(event.target.value);
            setProblem(null);
          }}
        />
        <Button kind="primary" size="small" type="submit" disabled={busy || typed.trim() === ""}>
          {busy && <Spinner size={11} />}
          Connect
        </Button>
        <Button kind="quiet" size="small" disabled={busy} onClick={onClose}>
          Cancel
        </Button>
      </div>
      {problem !== null && (
        <p className="project-repo-problem" role="alert">
          {problem}
        </p>
      )}
    </form>
  );
}

/** The account a new repository is made with, as its select says it. */
function accountWords(account: GithubAccount): string {
  const who = whoOf(account.login, account.host);
  return who === "" ? account.label : `${account.label} (${who})`;
}

/** The link to Settings → Accounts, at the GitHub group. */
function AddInSettings() {
  return (
    <button type="button" className="link" onClick={() => revealSetting("accounts", settingTarget(ACCOUNTS.github))}>
      {ADD_IN_SETTINGS}
    </button>
  );
}

/** Create on GitHub…: its name (the folder's), Private (on), the account; Octet's question first; the engine's refusals under it. */
export function CreateForm({
  project,
  machine,
  accounts,
  onClose,
}: {
  project: Project;
  machine: string | null;
  accounts: readonly GithubAccount[] | undefined;
  onClose: () => void;
}) {
  const usable = usableAccounts(accounts);
  const [name, setName] = useState(() => defaultRepositoryName(folderName(project.dir)));
  const [isPrivate, setPrivate] = useState(true);
  const own = project.github_account ?? null;
  const [chosen, setChosen] = useState<string | null>(null);
  const account = usable.find((entry) => entry.id === chosen) ?? usable.find((entry) => entry.id === own) ?? usable[0] ?? null;
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const id = useId();
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy || account === null || name.trim() === "") return;
    setBusy(true);
    setProblem(null);
    const { asked, problem: failure } = await createRepository(project.dir, machine, name, isPrivate, account.id);
    setBusy(false);
    if (!asked) return;
    if (failure !== null) setProblem(failure);
    else onClose();
  };
  return (
    <form className="project-repo-form" onSubmit={(event) => void submit(event)} onKeyDown={escapeCloses(onClose, busy)} noValidate>
      <div className="project-repo-fields">
        <label className="field">
          <span className="field-label">Name</span>
          <input
            id={`${id}-name`}
            className="text-input mono"
            type="text"
            value={name}
            readOnly={busy}
            autoFocus
            spellCheck={false}
            autoComplete="off"
            onChange={(event) => {
              setName(event.target.value);
              setProblem(null);
            }}
          />
        </label>
        <div className="field">
          <span className="field-label">Account</span>
          {usable.length === 0 ? (
            <AddInSettings />
          ) : (
            <select
              className="select"
              aria-label="Account"
              value={account?.id ?? ""}
              disabled={busy}
              onChange={(event) => setChosen(event.target.value)}
            >
              {usable.map((entry) => (
                <option key={entry.id} value={entry.id}>
                  {accountWords(entry)}
                </option>
              ))}
            </select>
          )}
        </div>
        <div className="field project-repo-private">
          <span className="field-label">{PRIVATE}</span>
          <span className="project-repo-switch">
            <Switch label={PRIVATE} checked={isPrivate} disabled={busy} onChange={setPrivate} />
          </span>
        </div>
      </div>
      <div className="project-repo-form-row project-repo-form-end">
        <Button kind="primary" size="small" type="submit" disabled={busy || account === null || name.trim() === ""}>
          {busy && <Spinner size={11} />}
          Create
        </Button>
        <Button kind="quiet" size="small" disabled={busy} onClick={onClose}>
          Cancel
        </Button>
      </div>
      {problem !== null && (
        <p className="project-repo-problem" role="alert">
          {problem}
        </p>
      )}
    </form>
  );
}

/**
 * "GitHub account": a select of the accounts, the computer's own first; one
 * that can no longer be used is greyed and marked. With no accounts the
 * link to Settings instead.
 */
function AccountRow({
  project,
  machine,
  accounts,
  change,
}: {
  project: Project;
  machine: string | null;
  accounts: readonly GithubAccount[] | undefined;
  change: boolean;
}) {
  const [saving, setSaving] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const id = useId();
  const current = project.github_account ?? "";
  // A change shows at once; the engine's answer is the list from then on.
  const [shown, setShown] = useState<string | null>(null);
  const value = shown ?? current;
  const latest = useRef(0);
  const list = accounts ?? [];
  const chosen = list.find((entry) => entry.id === value);
  const save = async (next: string) => {
    if (next === value) return;
    const mine = ++latest.current;
    setShown(next);
    setSaving(true);
    setProblem(null);
    const failure = await setProjectGithubAccount(project.dir, machine, next === "" ? null : next);
    if (latest.current !== mine) return;
    setSaving(false);
    setShown(null);
    if (failure !== null) setProblem(failure);
  };
  return (
    <div className="setting project-account">
      <div className="setting-text">
        <label className="setting-title" htmlFor={`${id}-account`}>
          {GITHUB_ACCOUNT}
        </label>
        {chosen !== undefined && chosen.usable === false && (
          <p className="setting-about project-account-unusable">
            <Icon name="alert" size={12} />
            {NOT_USABLE}
          </p>
        )}
        {problem !== null && (
          <p className="setting-about project-repo-problem" role="alert">
            {problem}
          </p>
        )}
      </div>
      {accounts !== undefined && (
        <div className="setting-control">
          {!change ? (
            // A device that may only look: what is set, as words.
            <span className="setting-about project-account-shown">
              {accountChoices(list).find((choice) => choice.value === value)?.label ?? COMPUTERS_OWN}
            </span>
          ) : list.length === 0 ? (
            <AddInSettings />
          ) : (
            <>
              {saving && <Spinner size={11} />}
              <select
                id={`${id}-account`}
                className="select project-account-select"
                value={value}
                disabled={!change || saving}
                onChange={(event) => void save(event.target.value)}
              >
                {accountChoices(list).map((choice) => (
                  <option key={choice.value} value={choice.value} disabled={!choice.usable && choice.value !== value}>
                    {choice.label}
                  </option>
                ))}
              </select>
            </>
          )}
        </div>
      )}
    </div>
  );
}
