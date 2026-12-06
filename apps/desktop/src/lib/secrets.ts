// This computer's secrets (capability `secrets`), as the page says them:
// Settings → Secrets (the lock's line, a secret's row and its menu, the
// questions asked before removing, what the Add form hands on, the
// commands said where the window cannot do it itself) and, in a thread, the
// question a use raises and a use's line. No value is ever here: a value and
// the passphrase go from their fields to the window's own program only.

import type { Question } from "./confirm";
import { answersItself } from "./elsewhere";
import { ago } from "./format";
import type { MachineState } from "./machines";
import type { MenuEntry } from "./menu";
import type { SecretInfo, SecretList, SecretLock, ServerRule } from "./types";

/** The engine keeps secrets the AI can use by name, and hands the AI its secret tools. */
export const SECRETS = "secrets";

export const SECTION_TITLE = "Secrets";
export const SECTION_ABOUT = "The AI can use these by name in a command. It never sees a value.";
export const ADD_SECRET = "Add secret";
export const ADD_TITLE = "Add a secret";
export const NO_SECRETS = "No secrets yet.";
export const SET_PASSPHRASE = "Set a passphrase…";
export const UNLOCK = "Unlock";
export const LOCK_NOW = "Lock now";
export const CHANGE_PASSPHRASE = "Change the passphrase…";
export const REMOVE_PASSPHRASE = "Remove the passphrase";
export const REPLACE_VALUE = "Replace the value…";
export const CHANGE = "Change…";
export const REMOVE = "Remove";
export const SEVERAL_LINES = "Several lines";
export const NOTE_LABEL = "Note for the AI";
export const NOTE_PLACEHOLDER = "What it is for. The AI sees this, never the value.";
export const VALUE_PLACEHOLDER = "Never shown again";

/** The lock's line: the state of the one lock of all the secrets. */
export const LOCK_WORDS: Record<SecretLock, string> = { none: "No passphrase", locked: "Locked", open: "Unlocked" };
/** How often the person is asked, as the Add and Change forms offer it. */
export const RULE_WORDS: Record<ServerRule, string> = { ask: "Every time", thread: "Once per thread" };
/** How often the person is asked, as a row says it. */
export const ASKS_WORDS: Record<ServerRule, string> = { ask: "Asks every time", thread: "Asks once per thread" };

// The engine's sentences (shown as they come; here for the page's own checks and the tests).
export const NAME_RULE = "A secret's name is 1 to 63 lower-case letters, digits and dashes, starting with a letter or digit.";
export const VALUE_TOO_SHORT = "A secret's value needs at least 8 characters: a shorter one cannot be kept out of what a command prints.";
export const VALUE_TOO_LONG = "A secret's value can be at most 14 KB.";
/** Where the key store is files: the reason the passphrase is asked first. */
export const NEEDS_PASSPHRASE =
  "On this computer secrets need a passphrase first: an AI program could otherwise read them from Octet's own folder.";
export const KEEPS_PASSPHRASE =
  "On this computer the secrets must keep their passphrase: an AI program could otherwise read them from Octet's own folder.";
export const LOCKED = "The secrets are locked. Unlock them first.";
export const WRONG_PASSPHRASE = "That passphrase does not open the secrets.";
export const WAIT_A_MINUTE = "Five wrong passphrases in a row: try again in a minute.";
export const SHORT_PASSPHRASE = "A passphrase needs at least 8 characters.";
export const OLD_NEEDED = "Type the passphrase the secrets have now, too.";
export const NONE_TO_REMOVE = "The secrets have no passphrase to remove.";
/** Said when the window's program is from before secrets. */
export const NEEDS_NEWER = "Secrets need a newer version of Octet.";

// ───────────────────────── whose secrets ─────────────────────────

// (This computer is "This PC" in the row, as over the thread list and on the Usage page: `THIS_PC`.)
/** What the row of computers is, said to a screen reader. */
export const CHOICE_LABEL = "Whose secrets";

/** One computer to choose in the tab: `machine` `null` is this one (on a phone, the one standing in). */
export interface SecretsChoice {
  machine: string | null;
  label: string;
}

/**
 * The choice of computer at the top of the tab: this one (`here.label`) when
 * its engine keeps secrets, then each other computer whose own engine
 * answers now (not Connect's copy) and keeps them. Empty, and no row drawn,
 * when there is no such other computer.
 */
export function secretsChoices(others: readonly MachineState[], here: { label: string; keeps: boolean }): SecretsChoice[] {
  const there = others.filter((machine) => answersItself(machine) && machine.capabilities.includes(SECRETS));
  if (there.length === 0) return [];
  return [
    ...(here.keeps ? [{ machine: null, label: here.label }] : []),
    ...there.map((machine) => ({ machine: machine.id, label: machine.name })),
  ];
}

/**
 * The computer whose secrets the tab shows: the one chosen while it is
 * offered; else this one (where this one keeps none, the first offered).
 */
export function secretsShown(wanted: string | null, choices: readonly SecretsChoice[], hereKeeps: boolean): string | null {
  if (wanted !== null && choices.some((choice) => choice.machine === wanted)) return wanted;
  return hereKeeps ? null : (choices[0]?.machine ?? null);
}

// ───────────────────────── a secret's row and the lock's line ─────────────────────────

/** When its value was last set, as the row says it ("Value set 3d ago"). */
export function valueSet(secret: Pick<SecretInfo, "changed">, now = Date.now()): string {
  return Number.isNaN(Date.parse(secret.changed)) ? "" : `Value set ${ago(secret.changed, now)}`;
}

export type SecretMenuId = "replace" | "change" | "remove";

/** A secret's "…" menu: nothing on a device that may only look. */
export function secretMenu(change: boolean): MenuEntry<SecretMenuId>[] {
  if (!change) return [];
  return [
    { id: "replace", label: REPLACE_VALUE },
    { id: "change", label: CHANGE },
    { id: "remove", label: REMOVE, destructive: true },
  ];
}

export type LockMenuId = "change-passphrase" | "remove-passphrase";

/** The lock's "…" menu: only where there is a passphrase; removing it not where one is required. */
export function lockMenu(list: Pick<SecretList, "lock" | "lock_required">, change: boolean): MenuEntry<LockMenuId>[] {
  if (!change || list.lock === "none") return [];
  const entries: MenuEntry<LockMenuId>[] = [{ id: "change-passphrase", label: CHANGE_PASSPHRASE }];
  if (!list.lock_required) entries.push({ id: "remove-passphrase", label: REMOVE_PASSPHRASE, destructive: true });
  return entries;
}

// ───────────────────────── done elsewhere ─────────────────────────

/** What is done to the lock, with its form here or its command elsewhere. */
export type LockForm = "set" | "unlock" | "change" | "remove";

export const ADD_COMMAND = "octet secret add <name>";
export const UNLOCK_COMMAND = "octet secret unlock";
export const PASSPHRASE_COMMAND = "octet secret passphrase";
export const REMOVE_PASSPHRASE_COMMAND = "octet secret passphrase --remove";

export function setCommand(name: string): string {
  return `octet secret set ${name}`;
}

/** Said in the section in place of Add secret where the window cannot add one, before the command. */
export function addElsewhere(computer: string): string {
  return `Add secrets on ${computer}:`;
}

export function replaceElsewhere(computer: string): string {
  return `Replace its value on ${computer}:`;
}

/** What the lock's form is, said where it cannot be done from here, and the command to type there. */
export function lockElsewhere(form: LockForm, computer: string): { said: string; command: string } {
  switch (form) {
    case "unlock":
      return { said: `Unlock them on ${computer}:`, command: UNLOCK_COMMAND };
    case "set":
      return { said: `Set the passphrase on ${computer}:`, command: PASSPHRASE_COMMAND };
    case "change":
      return { said: `Change the passphrase on ${computer}:`, command: PASSPHRASE_COMMAND };
    case "remove":
      return { said: `Remove the passphrase on ${computer}:`, command: REMOVE_PASSPHRASE_COMMAND };
  }
}

// ───────────────────────── questions ─────────────────────────

/** `computer`: where its value is kept (`null`: this computer). */
export function removeSecretQuestion(name: string, computer: string | null): Question {
  return {
    title: `Remove the secret ${name}?`,
    body: `Its value is deleted from ${computer ?? "this computer"}.`,
    yes: "Remove",
    destroys: true,
  };
}

export function removePassphraseQuestion(): Question {
  return {
    title: "Remove the secrets' passphrase?",
    body: "They stay in this computer's key store without a lock.",
    yes: "Remove",
    destroys: true,
  };
}

// ───────────────────────── the forms ─────────────────────────

/** What the window's own program is handed to keep a secret (`secret_add`): the value goes nowhere else. */
export interface SecretAddInput {
  name: string;
  note?: string;
  rule?: ServerRule;
  value: string;
}

export interface AddSecretForm {
  name: string;
  value: string;
  /** "Several lines": the value is a box of several lines (a key). */
  lines: boolean;
  note: string;
  rule: ServerRule;
}

export const EMPTY_SECRET: AddSecretForm = { name: "", value: "", lines: false, note: "", rule: "ask" };

const NAME = /^[a-z0-9][a-z0-9-]{0,62}$/;

/** The rule said under the name, only when what was typed breaks it (`null`: nothing typed, or a good name). */
export function nameProblem(typed: string): string | null {
  const name = typed.trim();
  return name === "" || NAME.test(name) ? null : NAME_RULE;
}

/** A pasted value without one line end at its end (the terminal does the same with a typed line). */
export function valueOf(typed: string): string {
  if (typed.endsWith("\r\n")) return typed.slice(0, -2);
  if (typed.endsWith("\n")) return typed.slice(0, -1);
  return typed;
}

/** Which field a sentence of the engine belongs under. */
export type SecretField = "name" | "value" | "note" | "passphrase" | "foot";

export function fieldOf(problem: string): SecretField {
  if (problem.startsWith("A secret's name") || problem.startsWith("There is already a secret called") || problem === "Type a name for the secret.") {
    return "name";
  }
  if (problem.startsWith("A secret's value") || problem === "Type the value.") return "value";
  if (problem.startsWith("A secret's note")) return "note";
  if (problem === NEEDS_PASSPHRASE || problem === KEEPS_PASSPHRASE || problem === NONE_TO_REMOVE) return "foot";
  return /passphrase/i.test(problem) ? "passphrase" : "foot";
}

/** What is wrong with the Add form before anything is handed on (`null`: nothing). The rest the engine says. */
export function addFormProblem(form: Pick<AddSecretForm, "name" | "value">): string | null {
  if (form.name.trim() === "") return "Type a name for the secret.";
  const name = nameProblem(form.name);
  if (name !== null) return name;
  if (valueOf(form.value) === "") return "Type the value.";
  return null;
}

/** What the Add form hands the window's own program. */
export function addInput(form: AddSecretForm): SecretAddInput {
  const note = form.note.trim();
  return { name: form.name.trim(), ...(note !== "" ? { note } : {}), rule: form.rule, value: valueOf(form.value) };
}

/**
 * What a dialog that takes a value asks first: the passphrase of locked
 * secrets (`unlock`), a new passphrase where one is required and none is set
 * (`lock`; also once the engine said so), else the secret itself.
 */
export type ValueStep = "unlock" | "lock" | "secret";

export function valueStep(list: Pick<SecretList, "lock" | "lock_required">, mustLock: boolean): ValueStep {
  if (list.lock === "locked") return "unlock";
  if (list.lock === "none" && (list.lock_required || mustLock)) return "lock";
  return "secret";
}

/** A new passphrase, typed twice (`null`: it can be sent). */
export function newPassphraseProblem(passphrase: string, repeat: string): string | null {
  if (passphrase === "") return "Type a passphrase.";
  if (passphrase.length < 8) return SHORT_PASSPHRASE;
  if (repeat !== passphrase) return "The two passphrases differ.";
  return null;
}

/** Said under *Once per thread* in Change… where the secrets have a passphrase, at the computer. */
export const ASK_ONCE_NEEDS = "Asking only once per thread needs the passphrase.";
/** The engine's sentence when `secret_change` is asked to loosen a secret while the secrets have a passphrase. */
export const ASK_ONCE_REFUSED = "Asking only once per thread needs the secrets' passphrase, typed at the computer itself.";

export function askOnceCommand(name: string): string {
  return `octet secret change ${name} --ask thread`;
}

export function askOnceElsewhere(computer: string): string {
  return `Let it ask once per thread on ${computer}:`;
}

/**
 * How Change… saves how often a secret asks: `change` as before (a rule in
 * `secret_change`); `passphrase`, from every time to once per thread where
 * the secrets have a passphrase, at the computer (the passphrase to the
 * window's program, `secret_ask_once`); `elsewhere`, the same at another
 * computer (the command to type there; only a changed note is sent).
 */
export type AskRoad = "change" | "passphrase" | "elsewhere";

export function askRoad(secret: Pick<SecretInfo, "rule">, rule: ServerRule, lock: SecretLock, here: boolean): AskRoad {
  if (secret.rule !== "ask" || rule !== "thread" || lock === "none") return "change";
  return here ? "passphrase" : "elsewhere";
}

/** What Change… sends the engine: only what changed (nothing secret is in it). */
export function secretChangeOf(
  secret: Pick<SecretInfo, "note" | "rule">,
  form: { note: string; rule: ServerRule },
): { note?: string; rule?: ServerRule } {
  const change: { note?: string; rule?: ServerRule } = {};
  if (form.note.trim() !== secret.note) change.note = form.note.trim();
  if (form.rule !== secret.rule) change.rule = form.rule;
  return change;
}

// ───────────────────────── the AI's tools ─────────────────────────

export type SecretToolKind = "run" | "list";

const TOOLS: Record<string, SecretToolKind> = { secret_run: "run", secret_list: "list" };

/** Which of Octet's secret tools a tool is, by any of the AI programs' namings (`null`: another tool). */
export function secretTool(name: string): SecretToolKind | null {
  let bare = name.trim();
  if (bare.endsWith("(octet MCP Server)")) bare = bare.slice(0, -"(octet MCP Server)".length).trimEnd();
  for (const prefix of ["mcp__octet__", "octet__", "octet.", "octet/", "octet:", "octet_"]) {
    if (bare.startsWith(prefix)) {
      bare = bare.slice(prefix.length);
      break;
    }
  }
  return TOOLS[bare] ?? null;
}

/** The secrets a command names with `$secret(name)`, each once, in the order they first stand. */
export function secretNames(command: string): string[] {
  const names: string[] = [];
  for (const found of command.matchAll(/\$secret\(([^)]*)\)/g)) {
    const name = (found[1] ?? "").trim();
    if (name !== "" && !names.includes(name)) names.push(name);
  }
  return names;
}

/** Names in a sentence: "a", "a and b", "a, b and c". */
export function namesInWords(names: readonly string[]): string {
  if (names.length <= 1) return names[0] ?? "";
  return `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
}

/** The card of the question a use raises: its head, the secrets it names, and the command whole. */
export interface SecretAsk {
  head: string;
  names: string[];
  /** Exactly as the AI wrote it, `$secret(name)` and all. */
  command: string;
}

const ASKED = "Run a command with the secret";

/** How the question of `secret_run` reads, from the event's fields (`null`: not a secret tool's). */
export function secretAsk(tool: string, summary: string, detail: unknown): SecretAsk | null {
  if (secretTool(tool) !== "run") return null;
  const command = typeof detail === "string" ? detail : detail == null ? "" : JSON.stringify(detail, null, 2);
  let names = secretNames(command);
  const text = summary.trim();
  if (names.length === 0 && text.startsWith(ASKED)) {
    const listed = text.slice(ASKED.length).replace(/^s?\s+/, "");
    names = listed.split(/, | and /).map((name) => name.trim()).filter((name) => name !== "");
  }
  const head = text !== "" ? text : names.length === 1 ? `${ASKED} ${names[0]}` : `${ASKED}s ${namesInWords(names)}`;
  return { head, names, command };
}

/** A use of a secret in the transcript: which tool, the secrets its command names, and the command. */
export interface SecretUse {
  kind: SecretToolKind;
  names: string[];
  /** The command as the AI wrote it ("" for a list). */
  command: string;
}

/** A secret tool's call, from its input (`null`: another tool). */
export function secretUse(tool: string, input: unknown): SecretUse | null {
  const kind = secretTool(tool);
  if (kind === null) return null;
  if (kind === "list") return { kind, names: [], command: "" };
  const fields = input !== null && typeof input === "object" && !Array.isArray(input) ? (input as Record<string, unknown>) : {};
  const command = typeof fields.command === "string" ? fields.command : "";
  return { kind, names: secretNames(command), command };
}

/** "api-token", "api-token and db-password", "3 secrets". */
function withWhat(names: readonly string[]): string {
  return names.length > 2 ? `${names.length} secrets` : namesInWords(names);
}

/**
 * The words of a use's line: "Ran with api-token" (two names: "… and …";
 * more: "Ran with 3 secrets"); one refused or denied "Not run with …";
 * while it has not ended (asked, or running) what is to be done.
 */
export function secretUseHead(use: SecretUse, failed: boolean, ended = true): string {
  if (use.kind === "list") return ended ? "Looked at the secrets" : "Look at the secrets";
  const what = withWhat(use.names);
  if (what === "") return !ended ? "Run a command" : failed ? "Not run" : "Ran a command";
  return !ended ? `Run with ${what}` : failed ? `Not run with ${what}` : `Ran with ${what}`;
}
