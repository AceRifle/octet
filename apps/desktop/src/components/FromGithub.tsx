// "From GitHub…" (capability `github_accounts`): a project that is only on
// GitHub, fetched onto a computer as one of its GitHub accounts. The panel
// has the account (a select when there are several), a search, and the
// account's repositories newest first; choosing one fetches it through the
// same progress as "Clone from an address…", and one that is a project there
// already is just chosen. Offered only while at least one account is usable.

import { useEffect, useRef, useState } from "react";

import {
  ALREADY_HERE,
  FROM_GITHUB,
  NO_REPOSITORIES,
  projectOfRepository,
  pushedWords,
  repositoryName,
  SEARCH_REPOSITORIES,
  usableAccounts,
  whoOf,
} from "../lib/github";
import {
  closeClone,
  cloneFromGithub,
  githubAccountsOf,
  githubReposSeen,
  hasGithub,
  loadGithubAccounts,
  loadGithubRepos,
  projectsOn,
  useStore,
} from "../lib/store";
import type { GithubAccount, GithubRepo } from "../lib/types";
import { CloneProgress } from "./ProjectsThere";
import { Button, Choice, Icon, Spinner } from "./ui";

/** A computer's GitHub accounts that can be used now (asked for when this is first drawn); empty when it has none, or cannot say. */
export function useUsableGithub(machine: string | null): GithubAccount[] {
  const capable = useStore((state) => hasGithub(state, machine));
  const capabilities = useStore((state) => (machine === null ? state.capabilities : (state.machines[machine]?.capabilities ?? null)));
  useEffect(() => {
    if (capable) void loadGithubAccounts(machine);
  }, [capable, machine, capabilities]);
  const accounts = useStore((state) => githubAccountsOf(state, machine));
  return usableAccounts(accounts);
}

/** How long typing in the search waits before GitHub is asked. */
const SEARCH_WAIT_MS = 250;

/**
 * The panel. `onChosen`: the folder of the project there (one that was
 * there already, or the one fetched). `onStart`: whoever shows the panel
 * follows the fetch itself (the folder browser of another computer);
 * without it the panel shows the progress and calls `onChosen` at the end.
 */
export function FromGithubPanel({
  machine,
  forDraft,
  onChosen,
  onBack,
  onStart,
  inDialog = false,
}: {
  /** Drawn in a dialog of its own: its title is the dialog's, and Back closes it. */
  inDialog?: boolean;
  machine: string | null;
  /** When it is done, the folder becomes the next thread's there. */
  forDraft: boolean;
  onChosen: (dir: string) => void;
  onBack: () => void;
  onStart?: () => void;
}) {
  const accounts = useUsableGithub(machine);
  const [chosen, setChosen] = useState<string | null>(null);
  const account = accounts.find((entry) => entry.id === chosen) ?? accounts[0] ?? null;
  const [search, setSearch] = useState("");
  // (The account's last list at once; asked again all the same.)
  const [repos, setRepos] = useState<GithubRepo[] | null>(() => (account === null ? null : githubReposSeen(machine, account.id)));
  const [problem, setProblem] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  /** Only the newest question's answer counts. */
  const asked = useRef(0);
  const projects = useStore((state) => projectsOn(state, machine));
  const clone = useStore((state) => (state.clone !== null && state.clone.machine === machine ? state.clone : null));
  /** A fetch was started here (and this panel follows it). */
  const [following, setFollowing] = useState(false);

  const accountId = account?.id ?? null;
  useEffect(() => {
    if (accountId === null) return;
    const mine = ++asked.current;
    setLoading(true);
    const timer = setTimeout(
      () => {
        loadGithubRepos(machine, accountId, search).then(
          (list) => {
            if (asked.current !== mine) return;
            setRepos(list);
            setProblem(null);
            setLoading(false);
          },
          (err: unknown) => {
            if (asked.current !== mine) return;
            setRepos([]);
            setProblem(err instanceof Error ? err.message : String(err));
            setLoading(false);
          },
        );
      },
      search.trim() === "" ? 0 : SEARCH_WAIT_MS,
    );
    return () => clearTimeout(timer);
  }, [machine, accountId, search]);

  // A fetch followed here is done: its folder is the one chosen.
  const fetched = following ? (clone?.done ?? null) : null;
  useEffect(() => {
    if (fetched === null) return;
    setFollowing(false);
    closeClone();
    onChosen(fetched);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [fetched]);
  // One that ended without a folder, and was put away (Back): the list again.
  useEffect(() => {
    if (following && clone === null) setFollowing(false);
  }, [following, clone]);

  if (following && clone !== null && clone.done === null) return <CloneProgress />;
  if (account === null) return null;

  const host = account.host;
  const choose = (repo: GithubRepo) => {
    const there = projectOfRepository(projects, repo, host);
    if (there !== undefined) {
      onChosen(there.dir);
      return;
    }
    if (onStart !== undefined) onStart();
    else setFollowing(true);
    void cloneFromGithub(machine, repo, account.id, forDraft);
  };

  return (
    <div className="clone-there github-panel">
      {!inDialog && <p className="panel-title">{FROM_GITHUB.replace("…", "")}</p>}
      {accounts.length > 1 && (
        <select
          className="select github-panel-account"
          aria-label="GitHub account"
          value={account.id}
          onChange={(event) => setChosen(event.target.value)}
        >
          {accounts.map((entry) => (
            <option key={entry.id} value={entry.id}>
              {`${entry.label} (${whoOf(entry.login, entry.host) || entry.host})`}
            </option>
          ))}
        </select>
      )}
      <input
        className="text-input"
        type="search"
        value={search}
        spellCheck={false}
        autoComplete="off"
        autoFocus
        aria-label={SEARCH_REPOSITORIES}
        placeholder={SEARCH_REPOSITORIES}
        onChange={(event) => setSearch(event.target.value)}
      />
      <div className="panel-list github-repos" aria-label="Repositories" aria-busy={loading}>
        {repos === null && loading && (
          <p className="panel-note">
            <Spinner size={11} /> Loading…
          </p>
        )}
        {repos !== null &&
          repos.map((repo) => {
            const there = projectOfRepository(projects, repo, host) !== undefined;
            const pushed = pushedWords(repo);
            const description = repo.description?.trim() ?? "";
            return (
              <Choice
                key={repositoryName(repo)}
                title={
                  <span className="github-repo-name">
                    <span className="mono">{repositoryName(repo)}</span>
                    {repo.private && (
                      <span className="github-repo-lock" role="img" aria-label="Private" title="Private">
                        <Icon name="lock" size={11} />
                      </span>
                    )}
                  </span>
                }
                detail={
                  description !== "" || pushed !== null ? (
                    <>
                      {description !== "" && <span className="github-repo-about">{description}</span>}
                      {pushed !== null && <span className="github-repo-pushed">{pushed}</span>}
                    </>
                  ) : undefined
                }
                trailing={there ? <span className="tag github-repo-here">{ALREADY_HERE}</span> : undefined}
                onClick={() => choose(repo)}
              />
            );
          })}
        {repos !== null && repos.length === 0 && !loading && problem === null && <p className="panel-note">{NO_REPOSITORIES}</p>}
      </div>
      {problem !== null && (
        <p className="panel-note folder-problem" role="alert">
          {problem}
        </p>
      )}
      <div className="panel-foot clone-actions">
        <Button size="small" kind="quiet" onClick={onBack}>
          {inDialog ? "Cancel" : "Back"}
        </Button>
      </div>
    </div>
  );
}
