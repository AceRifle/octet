// GitHub accounts and a project's repository (capability `github_accounts`),
// without the screens: an account's row in Settings → Accounts, what the two
// Add forms send, the question before an account is removed and before a
// repository is made, a project's Repository and GitHub account rows, Pull
// and Push in its "Work to merge" section, and the "From GitHub…" panel's
// rows. The account rows and their picker follow T3 Code's source control
// account settings (apps/web/src/components/settings/SourceControlAccountSettings.tsx,
// MIT, see THIRD-PARTY-NOTICES.md), in Octet's words. A pasted token never
// passes through here: it goes from its field to the window's own program.

import type { Question } from "./confirm";
import { ago } from "./format";
import type { GithubAccount, GithubLogin, GithubRepo, GithubRepository, ProjectInfo, ProjectWork } from "./types";

/** The engine has GitHub accounts and knows each project's repository. */
export const GITHUB_ACCOUNTS = "github_accounts";
/** Where an account is, when nothing else is said. */
export const GITHUB_HOST = "github.com";

// ───────────────────────── Settings → Accounts ─────────────────────────

export const HOW_GH = "from the GitHub program on this computer";
export const HOW_TOKEN = "a token kept by Octet";
export const NOT_USABLE = "No longer usable";
export const NO_ACCOUNT_YET = "No GitHub account yet.";
export const ADD_TITLE = "Add a GitHub account";
export const USE_LOGIN = "Use a login of the GitHub program";
export const PASTE_TOKEN = "Paste a token";
export const NO_GH_LOGINS = "The GitHub program (gh) has no login on this computer.";
export const TOKEN_NEEDS_NEWER = "Adding a GitHub token needs a newer version of Octet.";
/** Said on a phone in place of the token's field: a token is kept by a computer, and shared from there. */
export const tokenElsewhere = (computer: string): string =>
  `Add it on ${computer}, or on another of your computers: it is then shared with your other computers.`;

/** A GitHub account as its row shows it. */
export interface AccountRow {
  label: string;
  /** Its login ("octocat", "octocat on github.example.com"); "" while GitHub has not said. */
  who: string;
  /** How it is kept. */
  how: string;
  usable: boolean;
}

/** A login, with its host when that is not github.com. */
export function whoOf(login: string, host: string): string {
  if (login.trim() === "") return "";
  return host === "" || host.toLowerCase() === GITHUB_HOST ? login : `${login} on ${host}`;
}

export function accountRow(account: GithubAccount): AccountRow {
  return {
    label: account.label,
    who: whoOf(account.login, account.host),
    how: account.kind === "gh" ? HOW_GH : HOW_TOKEN,
    usable: account.usable !== false,
  };
}

/** The question before an account is removed, in Octet's own dialog. */
export function removeGithubQuestion(label: string): Question {
  return {
    title: `Remove ${label}?`,
    body: "Projects that use it will push as before, without an account.",
    yes: "Remove",
    destroys: true,
  };
}

/** Whether a login of gh is an account already (same login on the same host). */
export function loginAdded(accounts: readonly GithubAccount[], login: GithubLogin): boolean {
  return accounts.some(
    (account) =>
      account.kind === "gh" &&
      account.login.toLowerCase() === login.login.toLowerCase() &&
      account.host.toLowerCase() === login.host.toLowerCase(),
  );
}

/** A fresh id for an account the page adds itself. */
export function newAccountId(): string {
  const maker = (globalThis as { crypto?: { randomUUID?: () => string } }).crypto;
  if (typeof maker?.randomUUID === "function") return maker.randomUUID();
  return `gh-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
}

/** What is sent to add a login of gh: the login is its name too. */
export function ghLoginRequest(login: GithubLogin, id = newAccountId()): {
  id: string;
  label: string;
  host: string;
  login: string;
  kind: "gh";
} {
  return { id, label: login.login, host: login.host, login: login.login, kind: "gh" };
}

export interface TokenForm {
  label: string;
  token: string;
}

/** What is wrong with the token's form, as a sentence; `null` when it can be sent. */
export function tokenFormProblem(form: TokenForm): string | null {
  if (form.label.trim() === "") return "A GitHub account needs a name.";
  if (form.token.trim() === "") return "Paste the token first.";
  return null;
}

/** What is handed to the window's own program: tidied. */
export function tokenFormValues(form: TokenForm): { label: string; token: string } {
  return { label: form.label.trim(), token: form.token.trim() };
}

// ───────────────────────── a project's page ─────────────────────────

export const REPOSITORY = "Repository";
export const GITHUB_ACCOUNT = "GitHub account";
export const NO_REPOSITORY = "No repository yet.";
export const CONNECT = "Connect…";
export const CREATE = "Create on GitHub…";
export const CHANGE = "Change…";
export const OVER_SSH = "over SSH";
export const OVER_SSH_TITLE = "Pushes use your own SSH key, not an Octet account.";
export const COMPUTERS_OWN = "The computer's own";
export const ADD_IN_SETTINGS = "Add a GitHub account in Settings";
export const PRIVATE = "Private";

/** `owner/name`. */
export function repositoryName(repository: Pick<GithubRepository, "owner" | "name">): string {
  return `${repository.owner}/${repository.name}`;
}

/** Its page on GitHub. */
export function repositoryUrl(repository: GithubRepository): string {
  const host = repository.host.trim() === "" ? GITHUB_HOST : repository.host;
  return `https://${host}/${repository.owner}/${repository.name}`;
}

/** The Repository row: its name, its page, how it is known, and whether its pushes go over SSH. `null`: none is known. */
export function repositoryLine(project: Pick<ProjectInfo, "repository" | "remote" | "over_ssh">): {
  name: string;
  url: string;
  how: string;
  overSsh: boolean;
  setHere: boolean;
} | null {
  const repository = project.repository;
  if (repository == null) return null;
  const remote = project.remote?.trim() ?? "";
  return {
    name: repositoryName(repository),
    url: repositoryUrl(repository),
    how: remote === "" ? "set here" : `from the remote ${remote}`,
    overSsh: project.over_ssh === true,
    setHere: remote === "",
  };
}

/** One choice of the GitHub account select: `""` is the computer's own. */
export interface AccountChoice {
  value: string;
  label: string;
  usable: boolean;
}

/**
 * The select's choices: the computer's own first, then each account (label
 * and login); one not usable is marked (and greyed by the select; the row
 * says "No longer usable" under its title when it is the one chosen).
 */
export function accountChoices(accounts: readonly GithubAccount[]): AccountChoice[] {
  return [
    { value: "", label: COMPUTERS_OWN, usable: true },
    ...accounts.map((account) => {
      const who = whoOf(account.login, account.host);
      const name = who === "" ? account.label : `${account.label} (${who})`;
      const usable = account.usable !== false;
      return { value: account.id, label: usable ? name : `⚠ ${name}`, usable };
    }),
  ];
}

/**
 * A repository as typed into Connect: `owner/name`, or its address on
 * GitHub pasted whole (`https://github.com/owner/name.git`), as `owner/name`;
 * anything else as it was typed (the engine says what is wrong with it).
 */
export function typedRepository(typed: string): string {
  const text = typed.trim();
  const address = /^(?:https?:\/\/[^/\s]+\/|git@[^:\s]+:)([^/\s]+)\/([^/\s]+?)(?:\.git)?\/?$/i.exec(text);
  return address === null ? text : `${address[1]}/${address[2]}`;
}

/**
 * What is sent to keep a project's repository or account. To change only
 * the account, the repository it has is sent with it (as the engine wants);
 * to connect one, the account it has stays.
 */
export function repositorySetRequest(
  dir: string,
  project: Pick<ProjectInfo, "repository" | "github_account"> | undefined,
  change: { repository: string } | { account: string | null },
): { dir: string; repository: string | null; host?: string; account: string | null } {
  if ("repository" in change) {
    return { dir, repository: typedRepository(change.repository), account: project?.github_account ?? null };
  }
  const now = project?.repository ?? null;
  return now === null
    ? { dir, repository: null, account: change.account }
    : { dir, repository: repositoryName(now), host: now.host, account: change.account };
}

/** The question before a repository is made on GitHub, in Octet's own dialog. */
export function createQuestion(login: string, name: string, isPrivate: boolean): Question {
  return {
    title: `Create ${login}/${name.trim()} on GitHub?`,
    body: isPrivate ? "It will be private." : "It will be public: anyone can see it.",
    yes: "Create",
  };
}

/** What is sent to make the repository. */
export function createRequest(
  dir: string,
  name: string,
  isPrivate: boolean,
  account: string,
): { dir: string; name: string; private: boolean; account: string } {
  return { dir, name: name.trim(), private: isPrivate, account };
}

/** The name a new repository starts with: the folder's own, as GitHub takes it. */
export function defaultRepositoryName(folder: string): string {
  return folder.trim().replace(/\s+/g, "-").replace(/[^A-Za-z0-9._-]/g, "");
}

// ───────────────────────── "Work to merge" ─────────────────────────

export const PULL = "Pull";

/** "GitHub has 3 newer commits." (`from`: GitHub, or the remote's name when it is not GitHub). */
export function pullWords(count: number, from: string): string {
  return `${from} has ${count === 1 ? "1 newer commit" : `${count} newer commits`}.`;
}

/**
 * What GitHub has that the project's branch has not, for the section's first
 * line and its Pull: `null` when there is nothing (or the engine cannot say).
 * Named GitHub when the project's repository is known, else by its remote.
 */
export function pullOf(
  work: Pick<ProjectWork, "to_pull" | "remote">,
  project: Pick<ProjectInfo, "repository"> | undefined,
): { count: number; sentence: string } | null {
  const count = work.to_pull ?? 0;
  if (!(count > 0)) return null;
  const from = project?.repository != null || work.remote === null ? "GitHub" : work.remote;
  return { count, sentence: pullWords(count, from) };
}

/** Push's title: who pushes, when the project has an account (not over SSH: then the person's own key does). */
export function pushTitle(label: string | null, overSsh: boolean): string | undefined {
  return label === null || overSsh ? undefined : `Pushes as ${label}`;
}

// ───────────────────────── "From GitHub…" ─────────────────────────

export const FROM_GITHUB = "From GitHub…";
export const ALREADY_HERE = "Already here";
export const SEARCH_REPOSITORIES = "Search repositories";
export const NO_REPOSITORIES = "No repositories found.";

/** The accounts that can be used now. */
export function usableAccounts(accounts: readonly GithubAccount[] | undefined): GithubAccount[] {
  return (accounts ?? []).filter((account) => account.usable !== false);
}

/** The project of a computer that is this repository already (owner and name in any case, on the account's host). */
export function projectOfRepository<P extends { dir: string; repository?: GithubRepository | null }>(
  projects: readonly P[] | null,
  repo: Pick<GithubRepo, "owner" | "name">,
  host: string,
): P | undefined {
  const same = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();
  return (projects ?? []).find(
    (project) =>
      project.repository != null &&
      same(project.repository.owner, repo.owner) &&
      same(project.repository.name, repo.name) &&
      same(project.repository.host || GITHUB_HOST, host || GITHUB_HOST),
  );
}

/** "pushed 2d ago"; `null` when GitHub did not say. */
export function pushedWords(repo: Pick<GithubRepo, "pushed_at">, now = Date.now()): string | null {
  const when = repo.pushed_at ?? null;
  if (when === null || Number.isNaN(Date.parse(when))) return null;
  return `pushed ${ago(when, now)}`;
}

/** What is sent to fetch a repository onto a computer as an account. */
export function cloneRequest(repo: Pick<GithubRepo, "owner" | "name">, account: string): { address: string; account: string } {
  return { address: repositoryName(repo), account };
}
