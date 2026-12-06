// Settings → Secrets (capability `secrets`): this computer's secrets, which
// the AI uses by name in a command without ever seeing a value. The section
// follows T3 Code's Secrets page (apps/web/src/components/settings/
// SecretsSettings.tsx, MIT, see THIRD-PARTY-NOTICES.md): its title with the
// add button at the right, one row per item with its controls at the right,
// and a question before removing. A secret's name in mono and its masked
// value are T3 Code's provider "Variables" box (ProviderInstanceCard.tsx).
// The rows, the forms, the private fields, the choice of how often to ask
// and the command said elsewhere are the project page's Servers pieces
// (`ProjectServers.tsx`). A value and the passphrase go from their fields to
// the window's own program only: never into the store, a request, a notice
// or the console. Another computer's secrets (chosen in the row of computers
// at the top, as over the thread list), or a phone: what needs a value or the
// passphrase shows the command to type at that computer; a device that may
// only look sees the rows only.

import { useEffect, useId, useMemo, useRef, useState, type FormEvent, type MouseEvent } from "react";

import {
  ADD_COMMAND,
  ADD_SECRET,
  ADD_TITLE,
  addElsewhere,
  addFormProblem,
  addInput,
  ASK_ONCE_NEEDS,
  askOnceCommand,
  askOnceElsewhere,
  askRoad,
  ASKS_WORDS,
  CHOICE_LABEL,
  EMPTY_SECRET,
  fieldOf,
  LOCK_NOW,
  LOCK_WORDS,
  lockElsewhere,
  lockMenu,
  nameProblem,
  NEEDS_PASSPHRASE,
  newPassphraseProblem,
  NO_SECRETS,
  NOTE_LABEL,
  NOTE_PLACEHOLDER,
  replaceElsewhere,
  RULE_WORDS,
  secretMenu,
  secretsChoices,
  SECTION_ABOUT,
  SECTION_TITLE,
  SET_PASSPHRASE,
  setCommand,
  SEVERAL_LINES,
  UNLOCK,
  VALUE_PLACEHOLDER,
  valueOf,
  valueSet,
  valueStep,
  type AddSecretForm,
  type AskRoad,
  type LockForm,
  type LockMenuId,
  type SecretField,
  type SecretMenuId,
  type ValueStep,
} from "../lib/secrets";
import { SECRETS_TEXTS, settingTarget } from "../lib/settingstexts";
import { showMenu } from "../lib/showmenu";
import {
  addSecret,
  askRemovePassphrase,
  askRemoveSecret,
  changesSecrets,
  chooseSecretsMachine,
  hasSecrets,
  loadSecrets,
  lockSecrets,
  replaceSecret,
  saveSecretChange,
  secretsComputer,
  secretsHere,
  secretsHereLabel,
  secretsMachineOf,
  secretsOf,
  secretsOffered,
  secretsPassphrase,
  unlockSecrets,
  useStore,
} from "../lib/store";
import { THIS_PC } from "../lib/machines";
import type { SecretInfo, SecretList, SecretLock, ServerRule } from "../lib/types";
import { CommandLine, escapeCloses, PRIVATE_FIELD, Segments } from "./ProjectServers";
import { MarkedBox } from "./SettingRow";
import { SectionTitle } from "./SettingsSearch";
import { Button, Dialog, Icon, IconButton, Spinner, Switch } from "./ui";

/** A private box of several lines: as a private field (`PRIVATE_FIELD`), masked by its look. */
const PRIVATE_BOX = {
  autoComplete: "off",
  autoCorrect: "off",
  autoCapitalize: "off",
  spellCheck: false,
  "data-1p-ignore": true,
  "data-lpignore": "true",
  "data-bwignore": true,
} as const;

const RULES: readonly (readonly [ServerRule, string])[] = [
  ["ask", RULE_WORDS.ask],
  ["thread", RULE_WORDS.thread],
];

/** What is open under a secret's row, or under the lock's line (`name: null`). */
type Open = { name: string; form: "replace" | "change" } | { name: null; form: LockForm } | null;

/**
 * The section; nothing with an engine from before secrets. With another
 * connected computer that keeps secrets, a row of computers at its top
 * chooses whose secrets are shown (the thread list's row of computers).
 */
export function SecretsSettings() {
  const offered = useStore(secretsOffered);
  const machine = useStore(secretsMachineOf);
  const capable = useStore((state) => hasSecrets(state, machine));
  // Asked again when the engine is another one (it tells this window of changes only once asked).
  const capabilities = useStore((state) => (machine === null ? state.capabilities : state.machines[machine]?.connection));
  useEffect(() => {
    if (capable) void loadSecrets(machine);
  }, [capable, capabilities, machine]);
  const list = useStore((state) => secretsOf(state, machine));
  const change = useStore((state) => changesSecrets(state, machine));
  const computer = useStore((state) => secretsComputer(state, machine));
  const here = secretsHere(machine);
  const [adding, setAdding] = useState(false);
  const [replacing, setReplacing] = useState<string | null>(null);
  const [open, setOpen] = useState<Open>(null);
  // What was open for one computer is not left open for another.
  useEffect(() => {
    setOpen(null);
    setAdding(false);
    setReplacing(null);
  }, [machine]);
  if (!offered || !capable) return null;

  return (
    <section aria-label={SECTION_TITLE}>
      <MarkedBox target={settingTarget(SECRETS_TEXTS.add)} className="project-page-head secrets-head">
        <SectionTitle tab="secrets" />
        {change && here && (
          <Button size="small" icon="plus" onClick={() => setAdding(true)}>
            {ADD_SECRET}
          </Button>
        )}
      </MarkedBox>
      <p className="settings-lead servers-lead">{SECTION_ABOUT}</p>
      <WhoseSecrets machine={machine} />
      {change && !here && (
        <div className="servers-elsewhere">
          <p>{addElsewhere(computer)}</p>
          <CommandLine text={ADD_COMMAND} />
        </div>
      )}
      {list === undefined ? (
        <div className="card">
          <p className="provider-empty">
            <Spinner size={11} /> Loading…
          </p>
        </div>
      ) : (
        <div className="card server-rows secret-rows">
          <LockLine
            machine={machine}
            list={list}
            change={change}
            here={here}
            computer={computer}
            open={open !== null && open.name === null ? open.form : null}
            setOpen={(form) => setOpen(form === null ? null : { name: null, form })}
          />
          {list.secrets.length === 0 ? (
            <p className="provider-empty secret-none">{NO_SECRETS}</p>
          ) : (
            list.secrets.map((secret) => (
              <SecretRow
                key={secret.name}
                machine={machine}
                lock={list.lock}
                secret={secret}
                change={change}
                here={here}
                computer={computer}
                open={open !== null && open.name === secret.name ? open.form : null}
                setOpen={(form) => setOpen(form === null ? null : { name: secret.name, form })}
                replace={() => setReplacing(secret.name)}
              />
            ))
          )}
        </div>
      )}
      {adding && list !== undefined && <AddSecretDialog list={list} onClose={() => setAdding(false)} />}
      {replacing !== null && list !== undefined && <ReplaceValueDialog name={replacing} list={list} onClose={() => setReplacing(null)} />}
    </section>
  );
}

/**
 * The row of computers at the top (as over the thread list and on the Usage
 * page): this computer, and each other connected one that keeps secrets.
 * Not drawn when there is no such other computer.
 */
function WhoseSecrets({ machine }: { machine: string | null }) {
  const machines = useStore((state) => state.machines);
  const keeps = useStore((state) => hasSecrets(state, null));
  const label = useStore(secretsHereLabel);
  const choices = useMemo(() => secretsChoices(Object.values(machines), { label, keeps }), [machines, label, keeps]);
  if (choices.length === 0) return null;
  return (
    <div className="segments secrets-machines" role="group" aria-label={CHOICE_LABEL}>
      {choices.map((choice) => (
        <button
          key={choice.machine ?? ""}
          type="button"
          className={`segment ${machine === choice.machine ? "segment-selected" : ""}`}
          aria-pressed={machine === choice.machine}
          title={`The secrets on ${choice.machine === null && label === THIS_PC ? "this computer" : choice.label}`}
          onClick={() => chooseSecretsMachine(choice.machine)}
        >
          {choice.label}
        </button>
      ))}
    </div>
  );
}

/** The commands to type at the computer, where this window cannot do it itself. */
function Elsewhere({ said, command }: { said: string; command: string }) {
  return (
    <div className="project-repo-form server-form servers-elsewhere">
      <p>{said}</p>
      <CommandLine text={command} />
    </div>
  );
}

/** The lock's line: its state, the one button for it, and the "…" menu with the passphrase's changes. */
export function LockLine({
  machine,
  list,
  change,
  here,
  computer,
  open,
  setOpen,
}: {
  machine: string | null;
  list: SecretList;
  change: boolean;
  here: boolean;
  computer: string;
  open: LockForm | null;
  setOpen: (form: LockForm | null) => void;
}) {
  // A form opened for the lock as it was closes when the lock changes (here, or in another window).
  const was = useRef(list.lock);
  useEffect(() => {
    if (was.current === list.lock) return;
    was.current = list.lock;
    if (open !== null) setOpen(null);
  }, [list.lock, open, setOpen]);
  const entries = lockMenu(list, change);
  const toggle = (form: LockForm) => setOpen(open === form ? null : form);
  const menu = (event: MouseEvent<HTMLButtonElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    void showMenu({
      entries,
      at: { x: rect.right, y: rect.bottom },
      atPointer: false,
      byKey: event.detail === 0,
      onChoose: (id) => setOpen((id as LockMenuId) === "change-passphrase" ? "change" : "remove"),
    });
  };
  return (
    <>
      <MarkedBox target={settingTarget(SECRETS_TEXTS.passphrase)} className={`setting secret-lock secret-lock-${list.lock}`}>
        <div className="setting-text">
          <p className="setting-title secret-lock-state">
            <Icon name="lock" size={14} />
            {LOCK_WORDS[list.lock]}
          </p>
        </div>
        <div className="setting-control server-control">
          {change && list.lock === "none" && (
            <Button size="small" aria-expanded={open === "set"} onClick={() => toggle("set")}>
              {SET_PASSPHRASE}
            </Button>
          )}
          {change && list.lock === "locked" && (
            <Button size="small" aria-expanded={open === "unlock"} onClick={() => toggle("unlock")}>
              {UNLOCK}
            </Button>
          )}
          {change && list.lock === "open" && (
            <Button size="small" onClick={() => void lockSecrets(machine)}>
              {LOCK_NOW}
            </Button>
          )}
          {entries.length > 0 && <IconButton icon="ellipsis" size={16} label="Passphrase actions" className="server-more" onClick={menu} />}
        </div>
      </MarkedBox>
      {open !== null &&
        (here ? <PassphraseForm form={open} onClose={() => setOpen(null)} /> : <Elsewhere {...lockElsewhere(open, computer)} />)}
    </>
  );
}

/** One secret: its name in mono, its note, when its value was set; how often it asks, and its menu. */
export function SecretRow({
  machine,
  lock,
  secret,
  change,
  here,
  computer,
  open,
  setOpen,
  replace,
}: {
  machine: string | null;
  /** The lock of the secrets this one is among: loosening how often it asks needs the passphrase where there is one. */
  lock: SecretLock;
  secret: SecretInfo;
  change: boolean;
  here: boolean;
  computer: string;
  open: "replace" | "change" | null;
  setOpen: (form: "replace" | "change" | null) => void;
  replace: () => void;
}) {
  const entries = secretMenu(change);
  const menu = (event: MouseEvent<HTMLButtonElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    void showMenu({
      entries,
      at: { x: rect.right, y: rect.bottom },
      atPointer: false,
      byKey: event.detail === 0,
      onChoose: (id) => {
        switch (id as SecretMenuId) {
          case "replace":
            if (here) replace();
            else setOpen("replace");
            return;
          case "change":
            setOpen("change");
            return;
          case "remove":
            void askRemoveSecret(machine, secret.name);
            return;
        }
      },
    });
  };
  const when = valueSet(secret);
  return (
    <>
      <div className="setting server-row secret-row">
        <div className="setting-text">
          <p className="setting-title mono secret-name">{secret.name}</p>
          {secret.note !== "" && <p className="setting-about server-note">{secret.note}</p>}
          {when !== "" && <p className="setting-about secret-when">{when}</p>}
        </div>
        <div className="setting-control server-control">
          <span className="server-state">{ASKS_WORDS[secret.rule]}</span>
          {entries.length > 0 && <IconButton icon="ellipsis" size={16} label="Secret actions" className="server-more" onClick={menu} />}
        </div>
      </div>
      {open === "replace" && !here && <Elsewhere said={replaceElsewhere(computer)} command={setCommand(secret.name)} />}
      {open === "change" && (
        <ChangeSecretForm machine={machine} lock={lock} computer={computer} secret={secret} onClose={() => setOpen(null)} />
      )}
    </>
  );
}

/**
 * The lock's forms, at this computer: Unlock (the passphrase), Set a
 * passphrase… (twice), Change the passphrase… (the one now, the new one
 * twice), Remove the passphrase (the one now; asked first). What was typed
 * leaves its field before it is sent; the engine's refusal under the form.
 */
export function PassphraseForm({ form, onClose }: { form: LockForm; onClose: () => void }) {
  const [now, setNow] = useState("");
  const [next, setNext] = useState("");
  const [again, setAgain] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const id = useId();
  const wantsNow = form !== "set";
  const wantsNew = form === "set" || form === "change";
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    if (wantsNow && now === "") {
      setProblem(form === "unlock" ? "Type the passphrase." : "Type the passphrase the secrets have now.");
      return;
    }
    if (wantsNew) {
      const wrong = newPassphraseProblem(next, again);
      if (wrong !== null) {
        setProblem(wrong);
        return;
      }
    }
    if (form === "remove" && !(await askRemovePassphrase())) return;
    // (Out of the fields before it is sent: what was typed is not kept while the engine opens the lock.)
    const [typedNow, typedNew] = [now, next];
    setNow("");
    setNext("");
    setAgain("");
    setBusy(true);
    setProblem(null);
    const failure =
      form === "unlock" ? await unlockSecrets(typedNow) : await secretsPassphrase(wantsNow ? typedNow : null, wantsNew ? typedNew : null);
    setBusy(false);
    if (failure !== null) setProblem(failure);
    else onClose();
  };
  const field = (label: string, value: string, set: (value: string) => void, first: boolean, placeholder?: string) => (
    <input
      className="text-input"
      {...PRIVATE_FIELD}
      aria-label={label}
      placeholder={placeholder ?? label}
      value={value}
      readOnly={busy}
      autoFocus={first}
      aria-invalid={(problem !== null && fieldOf(problem) === "passphrase") || undefined}
      onChange={(event) => {
        set(event.target.value);
        setProblem(null);
      }}
    />
  );
  const button =
    form === "unlock" ? UNLOCK : form === "set" ? "Set" : form === "change" ? "Change" : "Remove";
  return (
    <form
      className="project-repo-form server-form secret-passphrase-form"
      onSubmit={(event) => void submit(event)}
      onKeyDown={escapeCloses(onClose, busy)}
      autoComplete="off"
      noValidate
    >
      {form === "unlock" ? (
        <label className="field-label" htmlFor={`${id}-now`}>
          The secrets' passphrase
        </label>
      ) : null}
      <div className="secret-passphrases">
        {wantsNow && (
          <input
            id={`${id}-now`}
            className="text-input"
            {...PRIVATE_FIELD}
            aria-label={form === "unlock" ? "The secrets' passphrase" : "The passphrase now"}
            placeholder={form === "unlock" ? undefined : "The passphrase now"}
            value={now}
            readOnly={busy}
            autoFocus
            aria-invalid={(problem !== null && fieldOf(problem) === "passphrase") || undefined}
            onChange={(event) => {
              setNow(event.target.value);
              setProblem(null);
            }}
          />
        )}
        {wantsNew && field(form === "change" ? "The new passphrase" : "Passphrase", next, setNext, !wantsNow, "At least 8 characters")}
        {wantsNew && field("The same passphrase again", again, setAgain, false)}
      </div>
      <div className="project-repo-form-row project-repo-form-end">
        <Button kind={form === "remove" ? "danger" : "primary"} size="small" type="submit" disabled={busy}>
          {busy && <Spinner size={11} />}
          {button}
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
 * Change…: the note and how often it asks; only what changed goes to the
 * engine. From every time to once per thread where the secrets have a
 * passphrase: at the computer, their passphrase is asked under the choice and
 * handed to the window's own program (`secret_ask_once`); at another
 * computer, the command to type there is shown and only the note is sent.
 */
export function ChangeSecretForm({
  machine = null,
  lock = "none",
  computer = "",
  secret,
  onClose,
}: {
  machine?: string | null;
  lock?: SecretLock;
  computer?: string;
  secret: SecretInfo;
  onClose: () => void;
}) {
  const [note, setNote] = useState(secret.note);
  const [rule, setRule] = useState<ServerRule>(secret.rule);
  const [passphrase, setPassphrase] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const road = askRoad(secret, rule, lock, secretsHere(machine));
  const passphraseSaid = road === "passphrase" && problem !== null && fieldOf(problem) === "passphrase" ? problem : null;
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    // (Out of its field before it is sent: what was typed is not kept while the engine checks it.)
    const typed = passphrase;
    setPassphrase("");
    setBusy(true);
    setProblem(null);
    const failure = await saveSecretChange(machine, secret, { note, rule, passphrase: typed }, lock);
    setBusy(false);
    if (failure !== null) setProblem(failure);
    else onClose();
  };
  return (
    <form className="project-repo-form server-form" onSubmit={(event) => void submit(event)} onKeyDown={escapeCloses(onClose, busy)} noValidate>
      <NoteField
        note={note}
        busy={busy}
        onNote={(value) => {
          setNote(value);
          setProblem(null);
        }}
      />
      <div className="field">
        <span className="field-label">Ask me</span>
        <Segments
          label="Ask me"
          value={rule}
          choices={RULES}
          disabled={busy}
          onChange={(value) => {
            setRule(value);
            setPassphrase("");
            setProblem(null);
          }}
        />
      </div>
      <AskOnceStep
        road={road}
        name={secret.name}
        computer={computer}
        passphrase={passphrase}
        busy={busy}
        problem={passphraseSaid}
        onPassphrase={(typed) => {
          setPassphrase(typed);
          setProblem(null);
        }}
      />
      <div className="project-repo-form-row project-repo-form-end">
        <Button kind="primary" size="small" type="submit" disabled={busy}>
          {busy && <Spinner size={11} />}
          Save
        </Button>
        <Button kind="quiet" size="small" disabled={busy} onClick={onClose}>
          Cancel
        </Button>
      </div>
      {problem !== null && passphraseSaid === null && (
        <p className="project-repo-problem" role="alert">
          {problem}
        </p>
      )}
    </form>
  );
}

/**
 * Under Change…'s choice of how often it asks, from every time to once per
 * thread where the secrets have a passphrase: at the computer, the secrets'
 * passphrase (a private field) with why, and the engine's refusal under it;
 * at another computer, the command to type there. Nothing on the old road.
 */
export function AskOnceStep({
  road,
  name,
  computer,
  passphrase,
  busy,
  problem,
  onPassphrase,
}: {
  road: AskRoad;
  name: string;
  computer: string;
  passphrase: string;
  busy: boolean;
  problem: string | null;
  onPassphrase: (typed: string) => void;
}) {
  const id = useId();
  if (road === "elsewhere") {
    return (
      <div className="servers-elsewhere secret-ask-once">
        <p>{askOnceElsewhere(computer)}</p>
        <CommandLine text={askOnceCommand(name)} />
      </div>
    );
  }
  if (road !== "passphrase") return null;
  return (
    <div className="field secret-ask-once">
      <label className="field-label" htmlFor={`${id}-passphrase`}>
        The secrets' passphrase
      </label>
      <input
        id={`${id}-passphrase`}
        className="text-input"
        {...PRIVATE_FIELD}
        value={passphrase}
        readOnly={busy}
        aria-invalid={problem !== null || undefined}
        onChange={(event) => onPassphrase(event.target.value)}
      />
      <p className="setting-about secret-why">{ASK_ONCE_NEEDS}</p>
      {problem !== null && (
        <p className="dialog-problem" role="alert">
          {problem}
        </p>
      )}
    </div>
  );
}

/** The note for the AI: one line. */
function NoteField({ note, busy, onNote, problem = null }: { note: string; busy: boolean; onNote: (note: string) => void; problem?: string | null }) {
  return (
    <label className="field server-field-note">
      <span className="field-label">{NOTE_LABEL}</span>
      <input
        className="text-input"
        type="text"
        value={note}
        readOnly={busy}
        maxLength={300}
        autoComplete="off"
        placeholder={NOTE_PLACEHOLDER}
        aria-invalid={problem !== null || undefined}
        onChange={(event) => onNote(event.target.value)}
      />
      {problem !== null && (
        <span className="dialog-problem" role="alert">
          {problem}
        </span>
      )}
    </label>
  );
}

/** The value: masked, never shown again; "Several lines" makes it a masked box (for a key). */
function ValueField({
  id,
  value,
  lines,
  busy,
  problem,
  first,
  onValue,
  onLines,
}: {
  id: string;
  value: string;
  lines: boolean;
  busy: boolean;
  problem: string | null;
  first: boolean;
  onValue: (value: string) => void;
  onLines: (lines: boolean) => void;
}) {
  const shared = {
    id: `${id}-value`,
    value,
    readOnly: busy,
    autoFocus: first,
    placeholder: VALUE_PLACEHOLDER,
    "aria-invalid": problem !== null || undefined,
  };
  return (
    <div className="field secret-value">
      <div className="secret-value-head">
        <label className="field-label" htmlFor={`${id}-value`}>
          Value
        </label>
        <span className="secret-lines">
          <span className="secret-lines-words" aria-hidden="true">
            {SEVERAL_LINES}
          </span>
          <Switch label={SEVERAL_LINES} checked={lines} disabled={busy} onChange={onLines} />
        </span>
      </div>
      {lines ? (
        <textarea className="text-input mono secret-box" rows={5} {...PRIVATE_BOX} {...shared} onChange={(event) => onValue(event.target.value)} />
      ) : (
        <input className="text-input mono" {...PRIVATE_FIELD} {...shared} onChange={(event) => onValue(event.target.value)} />
      )}
      {problem !== null && (
        <p className="dialog-problem" role="alert">
          {problem}
        </p>
      )}
    </div>
  );
}

/** What a value's dialog asks first: the passphrase of locked secrets, or a new one where it is required. */
function useValueStep(list: SecretList) {
  const [mustLock, setMustLock] = useState(false);
  const [passphrase, setPassphrase] = useState("");
  const [again, setAgain] = useState("");
  const step = valueStep(list, mustLock);
  /** Do the step: `null` when it was done, else the sentence. */
  const run = async (): Promise<string | null> => {
    const typed = passphrase;
    if (step === "unlock") {
      if (typed === "") return "Type the passphrase.";
      setPassphrase("");
      return unlockSecrets(typed);
    }
    const wrong = newPassphraseProblem(typed, again);
    if (wrong !== null) return wrong;
    setPassphrase("");
    setAgain("");
    return secretsPassphrase(null, typed);
  };
  return { step, mustLock: () => setMustLock(true), passphrase, again, setPassphrase, setAgain, run };
}

/** The step before the value: the lock opened, or a passphrase set (with the engine's reason, in one sentence). */
function StepFields({
  id,
  lock,
  busy,
  problem,
  edited,
}: {
  id: string;
  lock: ReturnType<typeof useValueStep>;
  busy: boolean;
  problem: string | null;
  edited: () => void;
}) {
  const said = problem !== null && fieldOf(problem) === "passphrase" ? problem : null;
  const input = (label: string, value: string, set: (value: string) => void, first: boolean, placeholder?: string) => (
    <input
      id={first ? `${id}-passphrase` : undefined}
      className="text-input"
      {...PRIVATE_FIELD}
      aria-label={label}
      placeholder={placeholder}
      value={value}
      readOnly={busy}
      autoFocus={first}
      aria-invalid={said !== null || undefined}
      onChange={(event) => {
        set(event.target.value);
        edited();
      }}
    />
  );
  if (lock.step === "unlock") {
    return (
      <div className="field">
        <label className="field-label" htmlFor={`${id}-passphrase`}>
          The secrets' passphrase
        </label>
        {input("The secrets' passphrase", lock.passphrase, lock.setPassphrase, true)}
        {said !== null && (
          <p className="dialog-problem" role="alert">
            {said}
          </p>
        )}
      </div>
    );
  }
  return (
    <div className="field">
      <p className="secret-why">{NEEDS_PASSPHRASE}</p>
      <div className="secret-passphrases">
        {input("Passphrase", lock.passphrase, lock.setPassphrase, true, "At least 8 characters")}
        {input("The same passphrase again", lock.again, lock.setAgain, false, "The same passphrase again")}
      </div>
      {said !== null && (
        <p className="dialog-problem" role="alert">
          {said}
        </p>
      )}
    </div>
  );
}

/** The dialog's buttons: Cancel, and what its step does. */
function ValueActions({ id, step, busy, done, onClose }: { id: string; step: ValueStep; busy: boolean; done: string; onClose: () => void }) {
  return (
    <>
      <Button disabled={busy} onClick={onClose}>
        Cancel
      </Button>
      <Button kind="primary" type="submit" form={id} disabled={busy}>
        {busy && <Spinner size={11} />}
        {step === "unlock" ? UNLOCK : step === "lock" ? "Set the passphrase" : done}
      </Button>
    </>
  );
}

/**
 * Add secret: its name (mono; the rule said under it only when it is
 * broken), its value, the note for the AI and how often to ask. Where the
 * secrets are locked their passphrase is asked first; where a passphrase is
 * required and none is set, a new one, twice. All of it goes to the window's
 * own program.
 */
export function AddSecretDialog({ list, onClose }: { list: SecretList; onClose: () => void }) {
  const [form, setForm] = useState<AddSecretForm>(EMPTY_SECRET);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const lock = useValueStep(list);
  const id = useId();
  const edit = (change: Partial<AddSecretForm>) => {
    setForm({ ...form, ...change });
    setProblem(null);
  };
  const where = problem === null ? null : fieldOf(problem);
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    setProblem(null);
    if (lock.step !== "secret") {
      setBusy(true);
      const failure = await lock.run();
      setBusy(false);
      setProblem(failure);
      return;
    }
    const wrong = addFormProblem(form);
    if (wrong !== null) {
      setProblem(wrong);
      return;
    }
    setBusy(true);
    const failure = await addSecret(addInput(form));
    setBusy(false);
    if (failure === null) {
      // (What was typed goes with the form.)
      setForm(EMPTY_SECRET);
      onClose();
      return;
    }
    // The engine says a passphrase is needed first: the next step asks it, with that reason.
    if (failure === NEEDS_PASSPHRASE) lock.mustLock();
    else setProblem(failure);
  };
  const nameSaid = where === "name" ? problem : nameProblem(form.name);
  return (
    <Dialog
      title={ADD_TITLE}
      className="dialog-server dialog-secret"
      wide
      onClose={() => !busy && onClose()}
      actions={<ValueActions id={id} step={lock.step} busy={busy} done="Add" onClose={onClose} />}
    >
      <form id={id} className="key-form secret-form" onSubmit={(event) => void submit(event)} autoComplete="off" noValidate>
        {lock.step !== "secret" ? (
          <StepFields id={id} lock={lock} busy={busy} problem={problem} edited={() => setProblem(null)} />
        ) : (
          <>
            <label className="field">
              <span className="field-label">Name</span>
              <input
                className="text-input mono"
                type="text"
                value={form.name}
                readOnly={busy}
                autoFocus
                spellCheck={false}
                autoComplete="off"
                autoCapitalize="off"
                autoCorrect="off"
                placeholder="api-token"
                aria-invalid={nameSaid !== null || undefined}
                onChange={(event) => edit({ name: event.target.value })}
              />
              {nameSaid !== null && (
                <span className="dialog-problem" role="alert">
                  {nameSaid}
                </span>
              )}
            </label>
            <ValueField
              id={id}
              value={form.value}
              lines={form.lines}
              busy={busy}
              problem={where === "value" ? problem : null}
              first={false}
              onValue={(value) => edit({ value })}
              onLines={(lines) => edit({ lines })}
            />
            <NoteField note={form.note} busy={busy} onNote={(note) => edit({ note })} problem={where === "note" ? problem : null} />
            <div className="field">
              <span className="field-label">Ask me</span>
              <Segments label="Ask me" value={form.rule} choices={RULES} disabled={busy} onChange={(rule) => edit({ rule })} />
            </div>
          </>
        )}
        {problem !== null && !underItsField(where, lock.step, ["name", "value", "note"]) && (
          <p className="dialog-problem" role="alert">
            {problem}
          </p>
        )}
      </form>
    </Dialog>
  );
}

/** Whether a sentence is said under the field it belongs to in this step (else at the form's foot). */
function underItsField(where: SecretField | null, step: ValueStep, fields: readonly SecretField[]): boolean {
  if (where === null) return false;
  return step === "secret" ? fields.includes(where) : where === "passphrase";
}

/** Replace the value…: a new value, through the window's own program (the lock first, as Add asks it). */
export function ReplaceValueDialog({ name, list, onClose }: { name: string; list: SecretList; onClose: () => void }) {
  const [value, setValue] = useState("");
  const [lines, setLines] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const lock = useValueStep(list);
  const id = useId();
  const where = problem === null ? null : fieldOf(problem);
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    setProblem(null);
    if (lock.step !== "secret") {
      setBusy(true);
      const failure = await lock.run();
      setBusy(false);
      setProblem(failure);
      return;
    }
    if (valueOf(value) === "") {
      setProblem("Type the value.");
      return;
    }
    setBusy(true);
    const failure = await replaceSecret(name, valueOf(value));
    setBusy(false);
    if (failure === null) {
      setValue("");
      onClose();
      return;
    }
    if (failure === NEEDS_PASSPHRASE) lock.mustLock();
    else setProblem(failure);
  };
  return (
    <Dialog
      title={`Replace the value of ${name}`}
      className="dialog-server dialog-secret"
      wide
      onClose={() => !busy && onClose()}
      actions={<ValueActions id={id} step={lock.step} busy={busy} done="Replace" onClose={onClose} />}
    >
      <form id={id} className="key-form secret-form" onSubmit={(event) => void submit(event)} autoComplete="off" noValidate>
        {lock.step !== "secret" ? (
          <StepFields id={id} lock={lock} busy={busy} problem={problem} edited={() => setProblem(null)} />
        ) : (
          <ValueField
            id={id}
            value={value}
            lines={lines}
            busy={busy}
            problem={where === "value" ? problem : null}
            first
            onValue={(typed) => {
              setValue(typed);
              setProblem(null);
            }}
            onLines={setLines}
          />
        )}
        {problem !== null && !underItsField(where, lock.step, ["value"]) && (
          <p className="dialog-problem" role="alert">
            {problem}
          </p>
        )}
      </form>
    </Dialog>
  );
}
