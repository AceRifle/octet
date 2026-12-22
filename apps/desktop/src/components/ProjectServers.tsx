// A project's page, after "Work to merge" (capability `project_servers`):
// "Servers", the servers the AI can run commands on through Octet without
// ever seeing a key. One row per server (its name, `user@host`, its note, its
// state and a "…" menu), Add server… with its form, the Unlock form, Change…,
// and the public key's dialog. The rows follow the project's other settings
// rows (T3 Code's project settings panel); a private field is T3 Code's
// secret request field (apps/web/src/components/chat/SecretRequestCard.tsx,
// MIT, see THIRD-PARTY-NOTICES.md): masked, nothing remembered or filled in,
// emptied the moment it is sent. A passphrase and a key file go to the
// window's own program only: never into the store, a request, a notice or
// the console. A device that may only look sees the rows and no controls.

import { useEffect, useId, useState, type FormEvent, type KeyboardEvent, type MouseEvent } from "react";

import { copyText } from "../lib/clipboard";
import { isImeEvent } from "../lib/ime";
import {
  aboutTheFile,
  ADD_SERVER,
  addCommand,
  addElsewhere,
  addFormProblem,
  addInput,
  addressOf,
  authorizedKeysLine,
  changeFormOf,
  changeOf,
  EMPTY_ADD,
  FORGET_IDENTITY,
  KEY_FILE_LOCKED,
  locks,
  NEEDS_PASSPHRASE,
  NO_SERVERS,
  RULE_WORDS,
  SECTION_ABOUT,
  SECTION_TITLE,
  serverMenu,
  serverState,
  STATE_WORDS,
  UNLOCK,
  unlockCommand,
  unlockElsewhere,
  type AddForm,
  type ChangeForm,
  type KeyWay,
  type ServerMenuId,
} from "../lib/servers";
import { showMenu } from "../lib/showmenu";
import {
  addServer,
  askForgetServerIdentity,
  askRemoveServer,
  changeServer,
  changesProjects,
  hasServers,
  loadServers,
  lockServer,
  pickKeyFile,
  projectServersOf,
  serversComputer,
  serversHere,
  unlockServer,
  useStore,
} from "../lib/store";
import type { ServerInfo, ServerRule } from "../lib/types";
import { Button, Dialog, Icon, IconButton, Spinner, Switch } from "./ui";

/**
 * Once the engine has said a key must have a passphrase on this computer,
 * the next Add form starts with it required (for as long as the window is open).
 */
let mustLockHere = false;

/** What a private field never does: remember, fill in, check spelling or offer a saved password. */
export const PRIVATE_FIELD = {
  type: "password",
  autoComplete: "off",
  autoCorrect: "off",
  autoCapitalize: "off",
  spellCheck: false,
  "data-1p-ignore": true,
  "data-lpignore": "true",
  "data-bwignore": true,
} as const;

/** Escape closes a form of the page, not the page. */
export function escapeCloses(close: () => void, busy: boolean) {
  return (event: KeyboardEvent) => {
    if (isImeEvent(event) || event.key !== "Escape") return;
    event.stopPropagation();
    if (!busy) close();
  };
}

type Open = { id: string; form: "unlock" | "change" } | null;

/** The section; nothing with an engine from before servers. */
export function ServersSection({ dir, machine }: { dir: string; machine: string | null }) {
  const capable = useStore((state) => hasServers(state, machine));
  const capabilities = useStore((state) => (machine === null ? state.capabilities : (state.machines[machine]?.capabilities ?? null)));
  useEffect(() => {
    if (capable) void loadServers(dir, machine);
  }, [capable, dir, machine, capabilities]);
  const servers = useStore((state) => projectServersOf(state, dir, machine));
  const change = useStore((state) => changesProjects(state, machine));
  const computer = useStore((state) => serversComputer(state, machine));
  const here = serversHere(machine);
  const [adding, setAdding] = useState(false);
  const [keyOf, setKeyOf] = useState<ServerInfo | null>(null);
  const [open, setOpen] = useState<Open>(null);
  if (!capable) return null;

  return (
    <section aria-label={SECTION_TITLE}>
      <div className="project-page-head">
        <h2>{SECTION_TITLE}</h2>
        {change && here && (
          <Button size="small" icon="plus" onClick={() => setAdding(true)}>
            {ADD_SERVER}
          </Button>
        )}
      </div>
      <p className="settings-lead servers-lead">{SECTION_ABOUT}</p>
      {change && !here && (
        <div className="servers-elsewhere">
          <p>{addElsewhere(computer)}</p>
          <CommandLine text={addCommand(dir)} />
        </div>
      )}
      {servers === undefined ? (
        <div className="card">
          <p className="provider-empty">
            <Spinner size={11} /> Loading…
          </p>
        </div>
      ) : servers.length === 0 ? (
        <div className="card">
          <p className="provider-empty">{NO_SERVERS}</p>
        </div>
      ) : (
        <div className="card server-rows">
          {servers.map((server) => (
            <ServerRow
              key={server.id}
              server={server}
              dir={dir}
              machine={machine}
              change={change}
              here={here}
              computer={computer}
              open={open?.id === server.id ? open.form : null}
              setOpen={(form) => setOpen(form === null ? null : { id: server.id, form })}
              showKey={() => setKeyOf(server)}
            />
          ))}
        </div>
      )}
      {adding && (
        <AddServerDialog
          dir={dir}
          onClose={() => setAdding(false)}
          onAdded={(server, made) => {
            setAdding(false);
            // A key made just now: its public half is what the person puts on the server.
            if (made) setKeyOf(server);
          }}
        />
      )}
      {keyOf !== null && <PublicKeyDialog server={keyOf} onClose={() => setKeyOf(null)} />}
    </section>
  );
}

/** A command to type in a terminal, in mono, with a copy button. */
export function CommandLine({ text }: { text: string }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 1500);
    return () => clearTimeout(timer);
  }, [copied]);
  return (
    <div className="server-command">
      <code className="mono">{text}</code>
      <IconButton
        icon={copied ? "check" : "copy"}
        size={14}
        label={copied ? "Copied" : "Copy"}
        onClick={() => void copyText(text).then((done) => setCopied(done))}
      />
    </div>
  );
}

/** One server: its name, `user@host`, its note; its state, Unlock or Forget its identity, and its menu. */
function ServerRow({
  server,
  dir,
  machine,
  change,
  here,
  computer,
  open,
  setOpen,
  showKey,
}: {
  server: ServerInfo;
  dir: string;
  machine: string | null;
  change: boolean;
  here: boolean;
  computer: string;
  open: "unlock" | "change" | null;
  setOpen: (form: "unlock" | "change" | null) => void;
  showKey: () => void;
}) {
  const state = serverState(server);
  const entries = serverMenu(server, change);
  const menu = (event: MouseEvent<HTMLButtonElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    void showMenu({
      entries,
      at: { x: rect.right, y: rect.bottom },
      atPointer: false,
      byKey: event.detail === 0,
      onChoose: (id) => {
        switch (id as ServerMenuId) {
          case "show-key":
            showKey();
            return;
          case "change":
            setOpen("change");
            return;
          case "lock":
            void lockServer(dir, machine, server.id);
            return;
          case "remove":
            void askRemoveServer(dir, machine, server.id);
            return;
        }
      },
    });
  };
  return (
    <>
      <div className={`setting server-row server-row-${state}`}>
        <div className="setting-text">
          <p className="setting-title server-name">{server.name}</p>
          <p className="setting-about mono server-address">{addressOf(server)}</p>
          {server.note !== "" && <p className="setting-about server-note">{server.note}</p>}
        </div>
        <div className="setting-control server-control">
          <span className={`server-state server-state-${state}`}>
            {state === "changed" && <Icon name="alert" size={13} />}
            {state === "locked" && <Icon name="lock" size={13} />}
            {STATE_WORDS[state]}
          </span>
          {change && state === "locked" && (
            <Button size="small" aria-expanded={open === "unlock"} onClick={() => setOpen(open === "unlock" ? null : "unlock")}>
              {UNLOCK}
            </Button>
          )}
          {change && state === "changed" && (
            <Button size="small" onClick={() => void askForgetServerIdentity(dir, machine, server.id)}>
              {FORGET_IDENTITY}
            </Button>
          )}
          {entries.length > 0 && <IconButton icon="ellipsis" size={16} label="Server actions" className="server-more" onClick={menu} />}
        </div>
      </div>
      {open === "unlock" &&
        (here ? (
          <UnlockForm server={server} dir={dir} onClose={() => setOpen(null)} />
        ) : (
          <div className="project-repo-form server-form servers-elsewhere">
            <p>{unlockElsewhere(computer)}</p>
            <CommandLine text={unlockCommand(dir, server.name)} />
          </div>
        ))}
      {open === "change" && <ChangeServerForm server={server} dir={dir} machine={machine} onClose={() => setOpen(null)} />}
    </>
  );
}

/** Unlock, at this computer: the passphrase, handed to the window's own program; the engine's refusal under it. */
export function UnlockForm({ server, dir, onClose }: { server: ServerInfo; dir: string; onClose: () => void }) {
  const [passphrase, setPassphrase] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const id = useId();
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy || passphrase === "") return;
    // (Out of the field before it is sent: what was typed is not kept while the program opens the key.)
    const typed = passphrase;
    setPassphrase("");
    setBusy(true);
    setProblem(null);
    const failure = await unlockServer(dir, server.id, typed);
    setBusy(false);
    if (failure !== null) setProblem(failure);
    else onClose();
  };
  return (
    <form className="project-repo-form server-form" onSubmit={(event) => void submit(event)} onKeyDown={escapeCloses(onClose, busy)} autoComplete="off" noValidate>
      <label className="field-label" htmlFor={`${id}-passphrase`}>
        The passphrase of {server.name}'s key
      </label>
      <div className="project-repo-form-row">
        <input
          id={`${id}-passphrase`}
          className="text-input"
          {...PRIVATE_FIELD}
          value={passphrase}
          readOnly={busy}
          autoFocus
          aria-invalid={problem !== null || undefined}
          onChange={(event) => {
            setPassphrase(event.target.value);
            setProblem(null);
          }}
        />
        <Button kind="primary" size="small" type="submit" disabled={busy || passphrase === ""}>
          {busy && <Spinner size={11} />}
          {UNLOCK}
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

/** Two choices side by side (T3 Code's segmented control, as Octet's GitHub Add has it). */
export function Segments<T extends string>({
  label,
  value,
  choices,
  disabled,
  onChange,
}: {
  label: string;
  value: T;
  choices: readonly (readonly [T, string])[];
  disabled: boolean;
  onChange: (value: T) => void;
}) {
  return (
    <div className="segments server-segments" role="radiogroup" aria-label={label}>
      {choices.map(([choice, words]) => (
        <button
          key={choice}
          type="button"
          role="radio"
          aria-checked={value === choice}
          className={`segment ${value === choice ? "segment-selected" : ""}`}
          disabled={disabled}
          onClick={() => onChange(choice)}
        >
          {words}
        </button>
      ))}
    </div>
  );
}

const RULES: readonly (readonly [ServerRule, string])[] = [
  ["ask", RULE_WORDS.ask],
  ["thread", RULE_WORDS.thread],
];

/** Change…: name, address, port, user, note and how it is asked; only what changed goes to the engine. */
export function ChangeServerForm({ server, dir, machine, onClose }: { server: ServerInfo; dir: string; machine: string | null; onClose: () => void }) {
  const [form, setForm] = useState<ChangeForm>(() => changeFormOf(server));
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const id = useId();
  const edit = (change: Partial<ChangeForm>) => {
    setForm({ ...form, ...change });
    setProblem(null);
  };
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    const planned = changeOf(server, form);
    if ("problem" in planned) {
      setProblem(planned.problem);
      return;
    }
    setBusy(true);
    setProblem(null);
    const failure = await changeServer(dir, machine, server.id, planned.change);
    setBusy(false);
    if (failure !== null) setProblem(failure);
    else onClose();
  };
  return (
    <form className="project-repo-form server-form" onSubmit={(event) => void submit(event)} onKeyDown={escapeCloses(onClose, busy)} noValidate>
      <ServerFields id={id} form={form} busy={busy} edit={edit} />
      <div className="field">
        <span className="field-label">Ask me</span>
        <Segments label="Ask me" value={form.rule} choices={RULES} disabled={busy} onChange={(rule) => edit({ rule })} />
      </div>
      <div className="project-repo-form-row project-repo-form-end">
        <Button kind="primary" size="small" type="submit" disabled={busy}>
          {busy && <Spinner size={11} />}
          Save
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

/** Name, address, port, user and note: the fields Add and Change have alike. */
function ServerFields({
  id,
  form,
  busy,
  edit,
  first = false,
}: {
  id: string;
  form: Pick<AddForm, "name" | "host" | "port" | "user" | "note">;
  busy: boolean;
  edit: (change: Partial<AddForm>) => void;
  first?: boolean;
}) {
  const field = (key: "name" | "host" | "port" | "user", label: string, placeholder: string, className = "") => (
    <label className={`field server-field ${className}`}>
      <span className="field-label">{label}</span>
      <input
        id={`${id}-${key}`}
        className={`text-input ${key === "name" ? "" : "mono"}`}
        type="text"
        inputMode={key === "port" ? "numeric" : undefined}
        value={form[key]}
        readOnly={busy}
        autoFocus={first && key === "name"}
        spellCheck={false}
        autoComplete="off"
        placeholder={placeholder}
        onChange={(event) => edit({ [key]: event.target.value })}
      />
    </label>
  );
  return (
    <>
      <div className="server-fields">
        {field("name", "Name", "staging", "server-field-name")}
        {field("host", "Address", "example.com", "server-field-host")}
        {field("port", "Port", "22", "server-field-port")}
        {field("user", "User", "deploy", "server-field-user")}
      </div>
      <label className="field server-field server-field-note">
        <span className="field-label">Note</span>
        <input
          id={`${id}-note`}
          className="text-input"
          type="text"
          value={form.note}
          readOnly={busy}
          maxLength={300}
          autoComplete="off"
          placeholder="What it is, for the AI"
          onChange={(event) => edit({ note: event.target.value })}
        />
      </label>
    </>
  );
}

/** What came of Add: the server (and whether its new key's public half is shown at once), or why not. */
export type AddOutcome = { added: ServerInfo; showKey: boolean } | { problem: string; mustLock: boolean; fileLocked: boolean };

/**
 * Add, from the form: its own checks first, then everything to the window's
 * own program. A key made just now has its public-key dialog opened; the
 * engine saying a key must be locked makes the passphrase required; the
 * program saying the key file is locked asks for its passphrase.
 */
export async function addFromForm(dir: string, form: AddForm, mustLock: boolean): Promise<AddOutcome> {
  const wrong = addFormProblem(form, mustLock);
  if (wrong !== null) return { problem: wrong, mustLock, fileLocked: false };
  const result = await addServer(addInput(dir, form, mustLock));
  if ("server" in result) return { added: result.server, showKey: form.key === "make" };
  return {
    problem: result.problem,
    mustLock: mustLock || result.problem === NEEDS_PASSPHRASE,
    fileLocked: result.problem === KEY_FILE_LOCKED,
  };
}

const KEY_WAYS: readonly (readonly [KeyWay, string])[] = [
  ["make", "Make a new key"],
  ["file", "Use a key I have"],
];

/**
 * Add server…: the server, how it is asked, and its key (a new one, or the
 * person's own file), with a passphrase: required where the engine said a
 * key must be locked, else behind "Lock it with a passphrase". All of it goes
 * to the window's own program.
 */
export function AddServerDialog({
  dir,
  onClose,
  onAdded,
}: {
  dir: string;
  onClose: () => void;
  onAdded: (server: ServerInfo, made: boolean) => void;
}) {
  const [form, setForm] = useState<AddForm>(EMPTY_ADD);
  const [mustLock, setMustLock] = useState(mustLockHere);
  /** The program said the key file is locked: its own passphrase is asked for. */
  const [fileLocked, setFileLocked] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const id = useId();
  const edit = (change: Partial<AddForm>) => {
    setForm({ ...form, ...change });
    setProblem(null);
  };
  const locking = locks(form, mustLock);
  /** A refusal about the chosen key file is said under the file choice. */
  const fileProblem = problem !== null && aboutTheFile(form, problem);
  const choose = async () => {
    const path = await pickKeyFile();
    if (path !== null) {
      setFileLocked(false);
      edit({ keyFile: path, keyFilePassphrase: "" });
    }
  };
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    setBusy(true);
    setProblem(null);
    const outcome = await addFromForm(dir, form, mustLock);
    setBusy(false);
    if ("added" in outcome) {
      // (What was typed goes with the form.)
      setForm(EMPTY_ADD);
      onAdded(outcome.added, outcome.showKey);
      return;
    }
    if (outcome.mustLock && !mustLock) {
      mustLockHere = true;
      setMustLock(true);
    }
    if (outcome.fileLocked) setFileLocked(true);
    setProblem(outcome.problem);
  };
  return (
    <Dialog
      title="Add a server"
      className="dialog-server"
      wide
      onClose={() => !busy && onClose()}
      actions={
        <>
          {busy && (
            <span className="dialog-status" role="status">
              <Spinner size={12} /> {form.key === "make" ? "Making the key…" : "Reading the key…"}
            </span>
          )}
          <Button disabled={busy} onClick={onClose}>
            Cancel
          </Button>
          <Button kind="primary" type="submit" form={id} disabled={busy}>
            Add
          </Button>
        </>
      }
    >
      <form id={id} className="key-form server-add" onSubmit={(event) => void submit(event)} autoComplete="off" noValidate>
        <ServerFields id={id} form={form} busy={busy} edit={edit} first />
        <div className="field">
          <span className="field-label">Ask me</span>
          <Segments label="Ask me" value={form.rule} choices={RULES} disabled={busy} onChange={(rule) => edit({ rule })} />
        </div>
        <div className="field">
          <span className="field-label">Key</span>
          <Segments label="Key" value={form.key} choices={KEY_WAYS} disabled={busy} onChange={(key) => edit({ key })} />
          {form.key === "file" && (
            <div className="server-file">
              <Button size="small" icon="file" disabled={busy} onClick={() => void choose()}>
                {form.keyFile === null ? "Choose file…" : "Choose another…"}
              </Button>
              {form.keyFile !== null && <span className="mono server-file-path">{form.keyFile}</span>}
            </div>
          )}
          {form.key === "file" && fileLocked && (
            <input
              className="text-input"
              {...PRIVATE_FIELD}
              aria-label="The key file's passphrase"
              placeholder="The key file's passphrase"
              value={form.keyFilePassphrase}
              readOnly={busy}
              onChange={(event) => edit({ keyFilePassphrase: event.target.value })}
            />
          )}
          {problem !== null && fileProblem && (
            <p className="dialog-problem server-file-problem" role="alert">
              {problem}
            </p>
          )}
        </div>
        <div className="field server-lock">
          <div className="server-lock-row">
            <span className="field-label">Lock it with a passphrase</span>
            <Switch label="Lock it with a passphrase" checked={locking} disabled={busy || mustLock} onChange={(lock) => edit({ lock })} />
          </div>
          {locking && (
            <div className="server-passphrases">
              <input
                className="text-input"
                {...PRIVATE_FIELD}
                aria-label="Passphrase"
                placeholder="At least 8 characters"
                value={form.passphrase}
                readOnly={busy}
                onChange={(event) => edit({ passphrase: event.target.value })}
              />
              <input
                className="text-input"
                {...PRIVATE_FIELD}
                aria-label="The same passphrase again"
                placeholder="The same passphrase again"
                value={form.repeat}
                readOnly={busy}
                onChange={(event) => edit({ repeat: event.target.value })}
              />
            </div>
          )}
        </div>
        {problem !== null && !fileProblem && (
          <p className="dialog-problem" role="alert">
            {problem}
          </p>
        )}
      </form>
    </Dialog>
  );
}

/** "Show the public key": the one line, a copy button, and where it goes on the server. */
export function PublicKeyDialog({ server, onClose }: { server: ServerInfo; onClose: () => void }) {
  const [copied, setCopied] = useState(false);
  return (
    <Dialog
      title={`The public key of ${server.name}`}
      className="dialog-server"
      wide
      onClose={onClose}
      actions={
        <Button kind="primary" onClick={onClose}>
          Done
        </Button>
      }
    >
      <div className="server-key">
        <pre className="server-key-line mono" tabIndex={0} aria-label="The public key">
          {server.key.public}
        </pre>
        <Button size="small" icon={copied ? "check" : "copy"} onClick={() => void copyText(server.key.public).then(setCopied)}>
          {copied ? "Copied" : "Copy"}
        </Button>
      </div>
      <p className="server-key-where">{authorizedKeysLine(server.user)}</p>
    </Dialog>
  );
}
