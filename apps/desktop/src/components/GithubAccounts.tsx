// Settings → Accounts, the GitHub group (capability `github_accounts`): the
// accounts git and gh act as, each drawn as an AI account's row (its name,
// its login and how it is kept, a mark when it can no longer be used, and
// Remove), and Add with its two ways: a login of the GitHub program, or a
// pasted token. The rows and the picker's words follow T3 Code's source
// control account settings (SourceControlAccountSettings.tsx, MIT, see
// THIRD-PARTY-NOTICES.md). The token lives in its field only, and only while
// the form is open; it goes to the window's own program and nowhere else.

import { useEffect, useId, useState, type FormEvent } from "react";

import {
  accountRow,
  ADD_TITLE,
  loginAdded,
  NO_ACCOUNT_YET,
  NO_GH_LOGINS,
  NOT_USABLE,
  PASTE_TOKEN,
  tokenElsewhere,
  tokenFormProblem,
  tokenFormValues,
  USE_LOGIN,
  whoOf,
} from "../lib/github";
import { atTheComputer } from "../lib/phone";
import { ACCOUNTS } from "../lib/settingstexts";
import {
  addGithubLogin,
  addGithubToken,
  askRemoveGithubAccount,
  changeSettings,
  changesGithub,
  githubAccountsOf,
  githubLoginsSeen,
  hasGithub,
  hereName,
  loadGithubAccounts,
  loadGithubLogins,
  useStore,
} from "../lib/store";
import type { GithubAccount, GithubLogin } from "../lib/types";
import { SubHead } from "./SettingRow";
import { Button, Dialog, Icon, IconButton, Spinner } from "./ui";

/** The GitHub group, under the AI accounts; nothing with an engine from before GitHub accounts. */
export function GithubAccounts() {
  const capable = useStore((state) => hasGithub(state, null));
  // Asked again when the engine is another one (it tells this window of changes only once asked).
  const capabilities = useStore((state) => state.capabilities);
  useEffect(() => {
    if (capable) void loadGithubAccounts(null);
  }, [capable, capabilities]);
  const accounts = useStore((state) => githubAccountsOf(state, null));
  const change = useStore((state) => changesGithub(state, null));
  const settings = useStore((state) => state.settings);
  const [adding, setAdding] = useState(false);
  if (!capable) return null;
  const list = accounts ?? [];
  const rules = settings?.github_owner_rules ?? {};
  return (
    <>
      <SubHead text={ACCOUNTS.github} className="settings-group" />
      <div className="provider github-accounts">
        <div className="provider-head">
          <h4 className="provider-name">
            <Icon name="git-branch" size={16} />
            <span>Accounts</span>
          </h4>
          {change && (
            <Button size="small" icon="plus" onClick={() => setAdding(true)}>
              {list.length === 0 ? "Add" : "Add another"}
            </Button>
          )}
        </div>
        {accounts === undefined ? (
          <p className="provider-empty">
            <Spinner size={11} /> Loading…
          </p>
        ) : list.length === 0 ? (
          <p className="provider-empty">{NO_ACCOUNT_YET}</p>
        ) : (
          <div className="card">
            {list.map((account) => (
              <GithubAccountCard key={account.id} account={account} change={change} />
            ))}
          </div>
        )}
        {(list.length > 0 || Object.keys(rules).length > 0) && (
          <GithubOwnerRules accounts={list} rules={rules} change={change} />
        )}
      </div>
      {adding && <AddGithubDialog accounts={list} onClose={() => setAdding(false)} />}
    </>
  );
}

/** Per-owner GitHub account auto-selection rules (`Settings::github_owner_rules`). */
function GithubOwnerRules({
  accounts,
  rules,
  change,
}: {
  accounts: readonly GithubAccount[];
  rules: Readonly<Record<string, string>>;
  change: boolean;
}) {
  const [owner, setOwner] = useState("");
  const [accountId, setAccountId] = useState(() => accounts[0]?.id ?? "");
  const effectiveAccountId = accounts.some((a) => a.id === accountId) ? accountId : (accounts[0]?.id ?? "");
  const entries = Object.entries(rules).sort(([a], [b]) => a.localeCompare(b));

  const onAdd = (event: FormEvent) => {
    event.preventDefault();
    const cleaned = owner.trim().toLowerCase();
    if (cleaned === "" || effectiveAccountId === "") return;
    void changeSettings({ github_owner_rules: { ...rules, [cleaned]: effectiveAccountId } });
    setOwner("");
  };

  const onRemove = (key: string) => {
    const next = { ...rules };
    delete next[key];
    void changeSettings({ github_owner_rules: next });
  };

  return (
    <div className="github-owner-rules" style={{ marginTop: 12 }}>
      <p className="setting-title">Automatic account by GitHub owner / org</p>
      <p className="setting-about">
        When a project has no GitHub account chosen explicitly, match its repository owner or organization automatically.
      </p>
      {entries.length > 0 && (
        <div className="card" style={{ marginTop: 6 }}>
          {entries.map(([key, id]) => {
            const label = accounts.find((account) => account.id === id)?.label ?? id;
            return (
              <div className="account" key={key}>
                <div className="account-main">
                  <p className="account-name">{key}</p>
                  <p className="account-who">{label}</p>
                </div>
                {change && (
                  <div className="account-actions">
                    <IconButton icon="trash" label={`Remove rule for ${key}`} onClick={() => onRemove(key)} />
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
      {change && accounts.length > 0 && (
        <form onSubmit={onAdd} style={{ display: "flex", gap: 6, alignItems: "center", marginTop: 8 }}>
          <input
            className="text-input"
            type="text"
            value={owner}
            spellCheck={false}
            placeholder="Owner or org (e.g. acme)"
            aria-label="GitHub owner or organization"
            onChange={(event) => setOwner(event.target.value)}
            style={{ flex: 1 }}
          />
          <select
            className="text-input"
            aria-label="GitHub account for owner"
            value={effectiveAccountId}
            onChange={(event) => setAccountId(event.target.value)}
          >
            {accounts.map((account) => (
              <option key={account.id} value={account.id}>
                {account.label}
              </option>
            ))}
          </select>
          <Button size="small" type="submit" disabled={owner.trim() === "" || effectiveAccountId === ""}>
            Add
          </Button>
        </form>
      )}
    </div>
  );
}

/** One account: its name (with the mark when it can no longer be used), its login and how it is kept, and Remove. */
export function GithubAccountCard({ account, change }: { account: GithubAccount; change: boolean }) {
  const row = accountRow(account);
  return (
    <div className={`account github-account ${row.usable ? "" : "github-account-unusable"}`}>
      <div className="account-main">
        <p className="account-name">
          {row.label}
          {!row.usable && (
            <span className="tag tag-warn github-unusable">
              <Icon name="alert" size={11} />
              {NOT_USABLE}
            </span>
          )}
        </p>
        <p className="account-who">{row.who === "" ? row.how : `${row.who} · ${row.how}`}</p>
      </div>
      {change && (
        <div className="account-actions">
          <IconButton icon="trash" label="Remove" onClick={() => void askRemoveGithubAccount(account.id, null)} />
        </div>
      )}
    </div>
  );
}

type Way = "gh" | "token";

/** Add: a login of the GitHub program on this computer, or a pasted token. */
export function AddGithubDialog({
  accounts,
  onClose,
  startWith = "gh",
}: {
  accounts: readonly GithubAccount[];
  onClose: () => void;
  startWith?: Way;
}) {
  const [way, setWay] = useState<Way>(startWith);
  const [busy, setBusy] = useState(false);
  const id = useId();
  return (
    <Dialog
      title={ADD_TITLE}
      onClose={() => !busy && onClose()}
      actions={
        <>
          {busy && way === "token" && (
            <span className="dialog-status" role="status">
              <Spinner size={12} /> Checking the token…
            </span>
          )}
          <Button disabled={busy} onClick={onClose}>
            {way === "gh" ? "Close" : "Cancel"}
          </Button>
          {way === "token" && atTheComputer() && (
            <Button kind="primary" type="submit" form={id} disabled={busy}>
              Add
            </Button>
          )}
        </>
      }
    >
      <div className="segments github-ways" role="radiogroup" aria-label="How">
        {(
          [
            ["gh", USE_LOGIN],
            ["token", PASTE_TOKEN],
          ] as const
        ).map(([value, label]) => (
          <button
            key={value}
            type="button"
            role="radio"
            aria-checked={way === value}
            className={`segment ${way === value ? "segment-selected" : ""}`}
            disabled={busy}
            onClick={() => setWay(value)}
          >
            {label}
          </button>
        ))}
      </div>
      {way === "gh" ? (
        <GhLogins accounts={accounts} busy={busy} setBusy={setBusy} onAdded={onClose} />
      ) : (
        <TokenForm formId={id} setBusy={setBusy} onAdded={onClose} />
      )}
    </Dialog>
  );
}

/** The logins of the GitHub program, each added with a click; one added already says so. */
function GhLogins({
  accounts,
  busy,
  setBusy,
  onAdded,
}: {
  accounts: readonly GithubAccount[];
  busy: boolean;
  setBusy: (busy: boolean) => void;
  onAdded: () => void;
}) {
  // (The last answer at once; asked again all the same.)
  const [logins, setLogins] = useState<GithubLogin[] | null>(() => githubLoginsSeen(null));
  const [adding, setAdding] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  useEffect(() => {
    let current = true;
    loadGithubLogins(null).then(
      (found) => current && setLogins(found),
      (err: unknown) => {
        if (!current) return;
        setLogins([]);
        setProblem(err instanceof Error ? err.message : String(err));
      },
    );
    return () => {
      current = false;
    };
  }, []);
  const add = async (login: GithubLogin) => {
    if (busy) return;
    setBusy(true);
    setAdding(`${login.host}\n${login.login}`);
    setProblem(null);
    const failure = await addGithubLogin(login, null);
    setBusy(false);
    setAdding(null);
    if (failure !== null) setProblem(failure);
    else onAdded();
  };
  if (logins === null) {
    return (
      <p className="key-note github-form">
        <Spinner size={11} /> Loading…
      </p>
    );
  }
  return (
    <div className="key-form github-form">
      {logins.length === 0 && problem === null ? (
        <p className="settings-note">{NO_GH_LOGINS}</p>
      ) : (
        <div className="card github-logins" aria-label="Logins of the GitHub program">
          {logins.map((login) => {
            const key = `${login.host}\n${login.login}`;
            const added = loginAdded(accounts, login);
            return (
              <div className="account" key={key}>
                <div className="account-main">
                  <p className="account-name">{whoOf(login.login, login.host)}</p>
                  {login.active && <p className="account-who">Active in the GitHub program</p>}
                </div>
                <div className="account-actions">
                  {added ? (
                    <span className="tag">Added</span>
                  ) : (
                    <Button size="small" icon="plus" disabled={busy} onClick={() => void add(login)}>
                      {adding === key && <Spinner size={11} />}
                      Add
                    </Button>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      )}
      {problem !== null && (
        <p className="dialog-problem" role="alert">
          {problem}
        </p>
      )}
    </div>
  );
}

/** A token pasted: its name and the token; what GitHub said of it under the field. Not on a phone: a computer keeps tokens. */
function TokenForm({ formId, setBusy, onAdded }: { formId: string; setBusy: (busy: boolean) => void; onAdded: () => void }) {
  const name = useStore(hereName);
  const [label, setLabel] = useState("");
  const [token, setToken] = useState("");
  const [shown, setShown] = useState(false);
  const [checking, setChecking] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const [tried, setTried] = useState(false);
  if (!atTheComputer()) return <p className="settings-note github-form">{tokenElsewhere(name)}</p>;

  const form = { label, token };
  const missing = tokenFormProblem(form);
  const said = problem ?? (tried ? missing : null);
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (checking) return;
    setTried(true);
    setProblem(null);
    if (missing !== null) return;
    const values = tokenFormValues(form);
    setChecking(true);
    setBusy(true);
    const failure = await addGithubToken(values.label, values.token);
    setChecking(false);
    setBusy(false);
    if (failure !== null) {
      // What was typed stays, so it can be put right.
      setProblem(failure);
      return;
    }
    setToken("");
    onAdded();
  };
  return (
    <form id={formId} className="key-form github-form" onSubmit={(event) => void submit(event)} noValidate>
      <label className="field">
        <span className="field-label">Name for this account</span>
        <input
          className="text-input"
          value={label}
          readOnly={checking}
          autoComplete="off"
          spellCheck={false}
          placeholder="Work"
          onChange={(event) => {
            setLabel(event.target.value);
            setProblem(null);
          }}
        />
      </label>
      <div className="field">
        <label className="field-label" htmlFor={`${formId}-token`}>
          The token
        </label>
        <div className="key-row">
          <input
            id={`${formId}-token`}
            className="text-input"
            type={shown ? "text" : "password"}
            value={token}
            readOnly={checking}
            autoFocus
            autoComplete="off"
            autoCorrect="off"
            autoCapitalize="off"
            spellCheck={false}
            placeholder="Paste the token"
            onChange={(event) => {
              setToken(event.target.value);
              setProblem(null);
            }}
          />
          <Button size="small" aria-pressed={shown} onClick={() => setShown(!shown)}>
            {shown ? "Hide" : "Show"}
          </Button>
        </div>
        {said !== null && (
          <p className="dialog-problem" role="alert">
            {said}
          </p>
        )}
      </div>
      <p className="key-note">The token is kept in this computer's password store. It is sent only to GitHub.</p>
    </form>
  );
}
