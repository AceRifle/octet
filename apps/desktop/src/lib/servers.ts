// A project's servers (capability `project_servers`), as the page says them:
// a server's row and its state, what its menu offers, the questions asked
// before forgetting its identity or removing it, what the Add and Change
// forms hand on (and to whom), the commands said where the window cannot do
// it itself, the card of the question a use raises, and a use's line in the
// transcript. No key is ever here: the engine keeps the keys, and a
// passphrase goes from its field to the window's own program only.

import type { Question } from "./confirm";
import type { MenuEntry } from "./menu";
import type { ServerInfo, ServerRule } from "./types";

/** The engine keeps servers for its projects and hands the AI its server tools. */
export const PROJECT_SERVERS = "project_servers";

export const SECTION_TITLE = "Servers";
export const SECTION_ABOUT = "The AI can run commands on these through Octet. It never sees a key.";
export const NO_SERVERS = "No servers yet.";
export const ADD_SERVER = "Add server…";
export const UNLOCK = "Unlock";
export const FORGET_IDENTITY = "Forget its identity";
export const SHOW_KEY = "Show the public key";
export const CHANGE = "Change…";
export const LOCK_NOW = "Lock now";
export const REMOVE = "Remove";
/** The engine's refusal of a passphrase (shown as it comes; here for the tests and the field's own check). */
export const WRONG_PASSPHRASE = "That passphrase does not open this key.";
/** The engine's sentence when a key must be locked on this computer: the passphrase is then required. */
export const NEEDS_PASSPHRASE =
  "On this computer a server's key must have a passphrase: an AI program could otherwise read it from Octet's own folder.";
/** Said when the window's program is from before servers. */
export const NEEDS_NEWER = "Adding a server needs a newer version of Octet.";
/** The window's program: a key file locked with a passphrase of its own, sent without it. */
export const KEY_FILE_LOCKED = "That key file is locked: type its passphrase too.";

export const RULE_WORDS: Record<ServerRule, string> = { ask: "Every time", thread: "Once per thread" };

// ───────────────────────── a server's row ─────────────────────────

/**
 * What a server's row says at its right. One whose identity changed is
 * refused until it is forgotten, so that comes first; then a locked key that
 * is not open; then one never used; else it is ready.
 */
export type ServerState = "changed" | "locked" | "new" | "ready";

export const STATE_WORDS: Record<ServerState, string> = {
  changed: "Its identity changed",
  locked: "Locked",
  new: "Never used yet",
  ready: "Ready",
};

export function serverState(server: Pick<ServerInfo, "host_key_changed" | "locked" | "unlocked" | "last_used">): ServerState {
  if (server.host_key_changed != null) return "changed";
  if (server.locked && !server.unlocked) return "locked";
  if (server.last_used == null || server.last_used === "") return "new";
  return "ready";
}

/** `user@host`, and `:port` when it is not 22. */
export function addressOf(server: Pick<ServerInfo, "user" | "host" | "port">): string {
  return `${server.user}@${server.host}${server.port === 22 ? "" : `:${server.port}`}`;
}

export type ServerMenuId = "show-key" | "change" | "lock" | "remove";

/** A server's "…" menu: nothing on a device that may only look. "Lock now" only for a locked key that is open. */
export function serverMenu(server: Pick<ServerInfo, "locked" | "unlocked">, change: boolean): MenuEntry<ServerMenuId>[] {
  if (!change) return [];
  const entries: MenuEntry<ServerMenuId>[] = [
    { id: "show-key", label: SHOW_KEY },
    { id: "change", label: CHANGE },
  ];
  if (server.locked && server.unlocked) entries.push({ id: "lock", label: LOCK_NOW });
  entries.push({ id: "remove", label: REMOVE, destructive: true });
  return entries;
}

/** The line under the public key in its dialog. */
export function authorizedKeysLine(user: string): string {
  return `Put this line into ~/.ssh/authorized_keys of ${user} on the server.`;
}

// ───────────────────────── done elsewhere ─────────────────────────

/** A folder as a terminal takes it, in quotes (as the engine's own line writes it). */
function quoted(folder: string): string {
  return `"${folder}"`;
}

/** Said where a locked key cannot be unlocked from here, before the command. */
export function unlockElsewhere(computer: string): string {
  return `Unlock it on ${computer}:`;
}

export function unlockCommand(folder: string, name: string): string {
  return `octet server unlock ${quoted(folder)} ${name}`;
}

/** Said in the section in place of Add server… where the window cannot add one, before the command. */
export function addElsewhere(computer: string): string {
  return `Add servers on ${computer}:`;
}

export function addCommand(folder: string): string {
  return `octet server add ${quoted(folder)} <name> --host <host> --user <user>`;
}

// ───────────────────────── questions ─────────────────────────

export function forgetIdentityQuestion(name: string): Question {
  return {
    title: `Forget ${name}'s identity?`,
    body: "The next use shows its new fingerprint and asks again.",
    yes: "Forget",
  };
}

/** `computer`: where its key is kept (`null`: this computer). */
export function removeServerQuestion(name: string, computer: string | null): Question {
  return {
    title: `Remove ${name}?`,
    body: `Its key is deleted from ${computer ?? "this computer"}. The server itself is not touched.`,
    yes: "Remove",
    destroys: true,
  };
}

// ───────────────────────── the forms ─────────────────────────

/** What the window's own program is handed to add a server (`server_add`): it makes or reads the key, never the page. */
export interface ServerAddInput {
  project: string;
  name: string;
  host: string;
  port?: number;
  user: string;
  note?: string;
  rule?: ServerRule;
  /** Lock the key with this (at least 8 characters). Left out: a key without a passphrase. */
  passphrase?: string;
  /** The person's own private key file. Left out: a new key is made. */
  keyFile?: string;
  /** The key file's own passphrase, when it has one. */
  keyFilePassphrase?: string;
}

export type KeyWay = "make" | "file";

export interface AddForm {
  name: string;
  host: string;
  port: string;
  user: string;
  note: string;
  rule: ServerRule;
  key: KeyWay;
  /** The key file chosen (`null`: none yet). */
  keyFile: string | null;
  /** "Lock it with a passphrase" (always so where the key must be locked). */
  lock: boolean;
  passphrase: string;
  repeat: string;
  keyFilePassphrase: string;
}

export const EMPTY_ADD: AddForm = {
  name: "",
  host: "",
  port: "22",
  user: "",
  note: "",
  rule: "ask",
  key: "make",
  keyFile: null,
  lock: false,
  passphrase: "",
  repeat: "",
  keyFilePassphrase: "",
};

const PORT_WORDS = "A server's port is a number from 1 to 65535.";

/** The port typed (empty: 22), or `null` when it is no port. */
export function portOf(typed: string): number | null {
  const text = typed.trim();
  if (text === "") return 22;
  if (!/^\d{1,5}$/.test(text)) return null;
  const port = Number(text);
  return port >= 1 && port <= 65535 ? port : null;
}

/** Whether the key gets a passphrase: asked for, or required where it must be locked. */
export function locks(form: Pick<AddForm, "lock">, mustLock: boolean): boolean {
  return mustLock || form.lock;
}

/** What is wrong with the Add form before anything is handed on (`null`: nothing). The rest the program and the engine say. */
export function addFormProblem(form: AddForm, mustLock: boolean): string | null {
  if (form.key === "file" && form.keyFile === null) return "Choose the key file first.";
  if (portOf(form.port) === null) return PORT_WORDS;
  if (locks(form, mustLock)) {
    if (form.passphrase === "") return "Type a passphrase for the key.";
    if (form.passphrase.length < 8) return "A passphrase needs at least 8 characters.";
    if (form.repeat !== form.passphrase) return "The two passphrases differ.";
  }
  return null;
}

/**
 * Whether a refusal of Add is about the key file the person chose (shown
 * under the file choice, like the program's refusal of a key Octet does not
 * use) rather than about the form as a whole (shown at its foot). The
 * passphrase the new key is locked with is not about the file; the key
 * file's own passphrase is.
 */
export function aboutTheFile(form: AddForm, problem: string): boolean {
  if (form.key !== "file") return false;
  if (problem === KEY_FILE_LOCKED || problem === WRONG_PASSPHRASE) return true;
  return !/passphrase/i.test(problem) && /\b(key|file)\b/i.test(problem);
}

/** What the Add form hands the window's own program: everything, the secrets too, and nothing to the engine. */
export function addInput(project: string, form: AddForm, mustLock: boolean): ServerAddInput {
  const note = form.note.trim();
  const input: ServerAddInput = {
    project,
    name: form.name.trim(),
    host: form.host.trim(),
    port: portOf(form.port) ?? 22,
    user: form.user.trim(),
    rule: form.rule,
  };
  if (note !== "") input.note = note;
  if (locks(form, mustLock)) input.passphrase = form.passphrase;
  if (form.key === "file" && form.keyFile !== null) {
    input.keyFile = form.keyFile;
    if (form.keyFilePassphrase !== "") input.keyFilePassphrase = form.keyFilePassphrase;
  }
  return input;
}

export interface ChangeForm {
  name: string;
  host: string;
  port: string;
  user: string;
  note: string;
  rule: ServerRule;
}

export function changeFormOf(server: ServerInfo): ChangeForm {
  return { name: server.name, host: server.host, port: String(server.port), user: server.user, note: server.note, rule: server.rule };
}

/** The fields of `server_set`: only those changed (nothing secret is in them). */
export type ServerChange = Partial<Pick<ServerInfo, "name" | "host" | "port" | "user" | "note" | "rule">>;

/** What Change… sends the engine, or what is wrong with it. An empty change sends nothing. */
export function changeOf(server: ServerInfo, form: ChangeForm): { change: ServerChange } | { problem: string } {
  const port = portOf(form.port);
  if (port === null) return { problem: PORT_WORDS };
  const change: ServerChange = {};
  if (form.name.trim() !== server.name) change.name = form.name.trim();
  if (form.host.trim() !== server.host) change.host = form.host.trim();
  if (port !== server.port) change.port = port;
  if (form.user.trim() !== server.user) change.user = form.user.trim();
  if (form.note.trim() !== server.note) change.note = form.note.trim();
  if (form.rule !== server.rule) change.rule = form.rule;
  return { change };
}

// ───────────────────────── the AI's tools ─────────────────────────

export type ServerToolKind = "run" | "upload" | "download" | "sync" | "list";

const TOOLS: Record<string, ServerToolKind> = {
  server_run: "run",
  server_upload: "upload",
  server_download: "download",
  server_sync: "sync",
  server_list: "list",
};

/** Which of Octet's server tools a tool is, by any of the AI programs' namings (`null`: another tool). */
export function serverTool(name: string): ServerToolKind | null {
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

/** The card of the question a use raises: its head, `user@host`, the command (or file) whole, and the fingerprint the first time. */
export interface ServerAsk {
  head: string;
  address: string;
  /** Exactly as the AI wrote it. */
  detail: string;
  /** "First time connecting. The server's fingerprint is SHA256:…" (`null`: it is known). */
  firstTime: string | null;
}

const ASKS: Record<Exclude<ServerToolKind, "list">, readonly { said: string; head: string }[]> = {
  run: [{ said: "Run a command on", head: "Run on" }],
  upload: [{ said: "Send a file to", head: "Send a file to" }],
  download: [{ said: "Fetch a file from", head: "Fetch a file from" }],
  sync: [
    { said: "Sync workspace & run on", head: "Sync & run on" },
    { said: "Sync workspace to", head: "Sync workspace to" },
  ],
};

const FIRST_TIME = "\n\nFirst time: its fingerprint is ";

/** How the question of a server tool reads, from the event's fields (`null`: not a server tool's). */
export function serverAsk(tool: string, summary: string, detail: unknown): ServerAsk | null {
  const kind = serverTool(tool);
  if (kind === null || kind === "list") return null;
  let name = "";
  let address = "";
  let matchedHead = "";
  const text = summary.trim();
  if (text.endsWith(")")) {
    const open = text.lastIndexOf(" (");
    for (const { said, head } of ASKS[kind]) {
      if (text.startsWith(`${said} `) && open > said.length) {
        name = text.slice(said.length + 1, open);
        address = text.slice(open + 2, -1);
        matchedHead = head;
        break;
      }
    }
  }
  const whole = typeof detail === "string" ? detail : detail == null ? "" : JSON.stringify(detail, null, 2);
  const at = whole.lastIndexOf(FIRST_TIME);
  const fingerprint = at < 0 ? null : whole.slice(at + FIRST_TIME.length).trim();
  return {
    head: name === "" ? text : `${matchedHead} ${name}`,
    address,
    detail: at < 0 ? whole : whole.slice(0, at),
    firstTime: fingerprint === null || fingerprint === "" ? null : `First time connecting. The server's fingerprint is ${fingerprint}`,
  };
}

/** A use of a server in the transcript: which tool, on which server, and its one line. */
export interface ServerUse {
  kind: ServerToolKind;
  /** The server's name, as the AI gave it ("" for a list). */
  server: string;
  /** The command, `from → to`, or sync destination/command. */
  summary: string;
  /** For `sync`: whether a command runs after extracting the workspace. */
  hasCommand?: boolean;
}

/** A server tool's call, from its input (`null`: another tool). */
export function serverUse(tool: string, input: unknown): ServerUse | null {
  const kind = serverTool(tool);
  if (kind === null) return null;
  const fields = input !== null && typeof input === "object" && !Array.isArray(input) ? (input as Record<string, unknown>) : {};
  const text = (key: string) => (typeof fields[key] === "string" ? (fields[key] as string) : "");
  const server = text("server").trim();
  if (kind === "list") return { kind, server: "", summary: "" };
  if (kind === "run") return { kind, server, summary: text("command") };
  if (kind === "sync") {
    const remoteDir = text("remote_dir").trim();
    const command = text("command").trim();
    const summary =
      remoteDir !== "" && command !== ""
        ? `${remoteDir} · ${command}`
        : command !== ""
          ? command
          : remoteDir;
    return command !== "" ? { kind, server, summary, hasCommand: true } : { kind, server, summary };
  }
  return { kind, server, summary: `${text("from")} → ${text("to")}` };
}

/**
 * The words of a use's line: what was done (or not) on which server; while
 * it has not ended (asked, or running), what is to be done, as the question
 * says it.
 */
export function serverUseHead(use: ServerUse, failed: boolean, ended = true): string {
  const on = use.server === "" ? "a server" : use.server;
  switch (use.kind) {
    case "list":
      return ended ? "Listed the project's servers" : "List the project's servers";
    case "run":
      return !ended ? `Run on ${on}` : failed ? `Not run on ${on}` : `Ran on ${on}`;
    case "upload":
      return !ended ? `Send a file to ${on}` : failed ? `Not sent to ${on}` : `Sent a file to ${on}`;
    case "download":
      return !ended ? `Fetch a file from ${on}` : failed ? `Not fetched from ${on}` : `Fetched a file from ${on}`;
    case "sync":
      if (use.hasCommand) {
        return !ended ? `Sync & run on ${on}` : failed ? `Not synced & run on ${on}` : `Synced & run on ${on}`;
      }
      return !ended ? `Sync workspace to ${on}` : failed ? `Not synced to ${on}` : `Synced workspace to ${on}`;
  }
}

/** What `server_run` gave back, as its result's text says it (`null`: not that). */
export interface RunOutput {
  /** `null`: it was ended before it finished. */
  exitCode: number | null;
  stdout: string;
  stderr: string;
  note: string | null;
}

export function runOutput(text: string): RunOutput | null {
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    return null;
  }
  if (parsed === null || typeof parsed !== "object" || Array.isArray(parsed) || !("exit_code" in parsed)) return null;
  const fields = parsed as Record<string, unknown>;
  const words = (key: string) => (typeof fields[key] === "string" ? (fields[key] as string) : "");
  return {
    exitCode: typeof fields.exit_code === "number" ? fields.exit_code : null,
    stdout: words("stdout"),
    stderr: words("stderr"),
    note: words("note") === "" ? null : words("note"),
  };
}

/** The line over a command's output: how it ended. */
export function exitWords(output: RunOutput): string {
  return output.exitCode === null ? "Ended before it finished" : `Exit code ${output.exitCode}`;
}
