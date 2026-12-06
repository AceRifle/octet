// Several computers in one window (Octet Connect): where a request goes,
// which thread lives where, what is offered for a thread on another
// computer, and the sentences said when one of them cannot be reached.
// Kept apart from the screens and the store so it can be tested.

import { ago } from "./format";
import { terminalsByThread } from "./terminal";
import type {
  Account,
  AccountElsewhere,
  ConnectDevice,
  ConnectInfo,
  Defaults,
  Isolation,
  MachineInfo,
  PermissionMode,
  Profile,
  ProviderCatalog,
  Request,
  SearchHit,
  Target,
  TerminalInfo,
  ThreadSnapshot,
} from "./types";

/** The settings a thread that does not exist yet will start with. */
export interface Draft {
  project: string | null;
  /**
   * The user chose "No project folder" (`project` is `null` then): just a
   * conversation. Left out or `false` with no `project`: nothing chosen yet
   * (see `draftFolder`).
   */
  noProject?: boolean;
  target: Target | null;
  profile: string | null;
  account: string | null;
  permission: PermissionMode;
  /** Where the thread will work: the project folder, or its own copy. */
  isolation: Isolation;
}

/** Another computer of the user's Connect, as this window knows it. */
export interface MachineState {
  /** Its id in the Connect: what a request is given to reach it. */
  id: string;
  name: string;
  /** It is connected to Connect right now. */
  online: boolean;
  /** This window's line to its engine: `up`, `down` (it is on, but not reached) or `off`. */
  reach: MachineInfo["reach"];
  /** The sentence that says why it is not reached, when there is one. */
  why: string | null;
  /** Connect keeps a copy of its conversations, which can be read while it cannot answer itself. */
  copy: boolean;
  /** It is on, but lets no other device in: a line to it reads Connect's copy. */
  closed: boolean;
  /**
   * What this window's line to it reads while that line is up: its own
   * engine (`machine`), or Connect's copy of its conversations (`copy`:
   * only reading works). `null` while there is no line.
   */
  reading: MachineInfo["reading"];
  /**
   * Set when this window's connection to Connect has stopped for good (this
   * computer was removed, say): the reason. Octet is not trying any more
   * then, and what was last known of this computer is not current.
   */
  stopped: string | null;
  /** The version of Octet there; empty while it is not known. */
  version: string;
  /** What its engine can do, by name. */
  capabilities: readonly string[];
  accounts: readonly Account[];
  catalog: readonly ProviderCatalog[];
  profiles: readonly Profile[];
  defaults: Defaults | null;
  /**
   * The subscriptions the user has on their other computers and not on this
   * one, as it says itself; `null` while it was not asked (or cannot say).
   */
  elsewhere: readonly AccountElsewhere[] | null;
  /** Its threads and lists have arrived at least once in this window. */
  ready: boolean;
  /** Counts how often it was reached: what was followed there before has to be followed again. */
  connection: number;
  /** What the next new thread there starts with. */
  draft: Draft;
  /** The folders used there lately, newest first. */
  recent: readonly string[];
}

export type Machines = Readonly<Record<string, MachineState>>;
/** Which computer a thread lives on; a thread of this computer is not in it. */
export type Homes = Readonly<Record<string, string>>;
type Threads = Readonly<Record<string, ThreadSnapshot>>;

// ───────────────────────── where a request goes ─────────────────────────

const TERMINAL_BY_ID = ["terminal_attach", "terminal_detach", "terminal_input", "terminal_resize", "terminal_close"];

/** The thread a request is about: the one it names, else the one it names as parent. */
export function threadOf(req: Request): string | null {
  if (typeof req === "string") return null;
  const body: unknown = Object.values(req)[0];
  if (typeof body !== "object" || body === null) return null;
  const named = body as { thread?: unknown; parent?: unknown };
  if (typeof named.thread === "string" && named.thread !== "") return named.thread;
  if (typeof named.parent === "string" && named.parent !== "") return named.parent;
  return null;
}

/** The terminal a request is about, for the requests that name one by its id. */
export function terminalOf(req: Request): string | null {
  if (typeof req === "string") return null;
  const [kind, body] = Object.entries(req)[0] ?? [];
  if (kind === undefined || !TERMINAL_BY_ID.includes(kind)) return null;
  const id = (body as { id?: unknown } | null)?.id;
  return typeof id === "string" ? id : null;
}

/**
 * The computer a request goes to; `null` is this computer. The one it was
 * told wins; else where the request's thread (or parent) lives; else, for a
 * request about a terminal, where that terminal's thread lives.
 */
export function machineFor(
  req: Request,
  known: { home: Homes; terminals: Readonly<Record<string, readonly TerminalInfo[]>> },
  told?: string | null,
): string | null {
  if (told !== undefined && told !== null && told !== "") return told;
  const thread = threadOf(req);
  if (thread !== null) return known.home[thread] ?? null;
  const terminal = terminalOf(req);
  if (terminal === null) return null;
  for (const [owner, list] of Object.entries(known.terminals)) {
    if (list.some((entry) => entry.id === terminal)) return known.home[owner] ?? null;
  }
  return null;
}

// ───────────────────────── the threads of several computers in one list ─────────────────────────

/** This computer's threads as its engine just listed them, beside the other computers' as they were. */
export function withLocalThreads(threads: Threads, home: Homes, local: readonly ThreadSnapshot[]): Record<string, ThreadSnapshot> {
  const now: Record<string, ThreadSnapshot> = {};
  for (const [id, thread] of Object.entries(threads)) if (id in home) now[id] = thread;
  for (const thread of local) now[thread.meta.id] = thread;
  return now;
}

/**
 * Another computer's threads as it just listed them, put in all at once:
 * the ones it has now are in, the ones it had before and has no longer are
 * out (`gone`). Everybody else's threads stay as they are.
 */
export function withMachineThreads(
  threads: Threads,
  home: Homes,
  machine: string,
  listed: readonly ThreadSnapshot[],
): { threads: Record<string, ThreadSnapshot>; home: Record<string, string>; gone: string[] } {
  const now = { ...threads };
  const lives = { ...home };
  const has = new Set(listed.map((thread) => thread.meta.id));
  const gone: string[] = [];
  for (const [id, where] of Object.entries(home)) {
    if (where !== machine || has.has(id)) continue;
    delete now[id];
    delete lives[id];
    gone.push(id);
  }
  for (const thread of listed) {
    now[thread.meta.id] = thread;
    lives[thread.meta.id] = machine;
  }
  return { threads: now, home: lives, gone };
}

/** The same with nothing listed: a computer that left takes its threads along. */
export function withoutMachine(threads: Threads, home: Homes, machine: string) {
  return withMachineThreads(threads, home, machine, []);
}

/** The terminals of a computer's threads as it just listed them, beside everybody else's. */
export function withMachineTerminals(
  terminals: Readonly<Record<string, readonly TerminalInfo[]>>,
  home: Homes,
  machine: string | null,
  listed: readonly TerminalInfo[],
): Record<string, readonly TerminalInfo[]> {
  const now: Record<string, readonly TerminalInfo[]> = {};
  for (const [thread, list] of Object.entries(terminals)) {
    if ((home[thread] ?? null) !== machine) now[thread] = list;
  }
  return { ...now, ...terminalsByThread(listed) };
}

/** A record without some of its keys; the record itself when none of them is in it. */
export function without<T>(record: Readonly<Record<string, T>>, keys: readonly string[]): Readonly<Record<string, T>> {
  if (!keys.some((key) => key in record)) return record;
  const rest = { ...record };
  for (const key of keys) delete rest[key];
  return rest;
}

// ───────────────────────── what Connect says, kept per computer ─────────────────────────

const PERMISSION_MODES: readonly PermissionMode[] = ["ask", "accept_edits", "plan", "full_auto"];
const ISOLATION_MODES: readonly Isolation[] = ["auto", "folder", "copy"];

/** Remembered draft settings read from storage (any subset of fields). */
export interface RememberedDraft {
  target?: Target | null;
  profile?: string | null;
  account?: string | null;
  permission?: PermissionMode;
  isolation?: Isolation;
}

/** Parse a remembered `PermissionMode`, or `undefined` if missing or unknown. */
export function parseRememberedPermission(raw: string | null): PermissionMode | undefined {
  return raw !== null && (PERMISSION_MODES as readonly string[]).includes(raw) ? (raw as PermissionMode) : undefined;
}

/** Parse a remembered `Isolation`, or `undefined` if missing or unknown. */
export function parseRememberedIsolation(raw: string | null): Isolation | undefined {
  return raw !== null && (ISOLATION_MODES as readonly string[]).includes(raw) ? (raw as Isolation) : undefined;
}

/** Parse a remembered JSON-serialized `Target`, or `undefined` if missing or invalid. */
export function parseRememberedTarget(raw: string | null): Target | undefined {
  if (raw === null || raw === "") return undefined;
  try {
    const parsed: unknown = JSON.parse(raw);
    if (
      typeof parsed === "object" &&
      parsed !== null &&
      typeof (parsed as Record<string, unknown>).provider === "string" &&
      typeof (parsed as Record<string, unknown>).model === "string"
    ) {
      const rec = parsed as Record<string, unknown>;
      if (rec.provider === "" || rec.model === "") return undefined;
      const target: Target = { provider: rec.provider as string, model: rec.model as string };
      if (typeof rec.effort === "string" && rec.effort !== "") target.effort = rec.effort;
      if (typeof rec.options === "object" && rec.options !== null && !Array.isArray(rec.options)) {
        const opts: Record<string, unknown> = {};
        for (const [k, v] of Object.entries(rec.options as Record<string, unknown>)) {
          if (typeof v === "boolean" || typeof v === "string" || typeof v === "number") opts[k] = v;
        }
        if (Object.keys(opts).length > 0) target.options = opts;
      }
      return target;
    }
  } catch {
    // Ignore malformed JSON.
  }
  return undefined;
}

export function draftFrom(defaults: Defaults | null, before: Pick<Draft, "project" | "isolation" | "noProject">): Draft {
  const usable = defaults !== null && defaults.target.provider !== "" && defaults.target.model !== "";
  return {
    project: before.project,
    ...(before.noProject === true && before.project === null ? { noProject: true } : {}),
    target: usable ? defaults.target : null,
    profile: defaults?.profile ?? null,
    account: defaults?.account ?? null,
    permission: defaults?.permission ?? "ask",
    isolation: defaults?.isolation ?? before.isolation,
  };
}

/**
 * Merge engine `defaults` with any locally remembered draft settings.
 * Remembered fields win when present; unset fields fall back to engine defaults.
 */
export function mergeDraftWithDefaults(
  defaults: Defaults | null,
  before: Pick<Draft, "project" | "isolation" | "noProject">,
  kept: RememberedDraft,
): Draft {
  const base = draftFrom(defaults, before);
  const hasProfile = kept.profile !== undefined && kept.profile !== null;
  const hasTarget = kept.target !== undefined && kept.target !== null;
  const target = hasProfile ? base.target : hasTarget ? kept.target! : base.target;
  const profile = hasProfile ? kept.profile! : hasTarget ? null : base.profile;
  const account = hasProfile
    ? null
    : kept.account !== undefined
      ? kept.account
      : hasTarget && base.target?.provider !== kept.target!.provider
        ? null
        : base.account;
  return {
    ...base,
    target,
    profile,
    account,
    permission: kept.permission ?? base.permission,
    isolation: kept.isolation ?? base.isolation,
  };
}

/**
 * The other computers of the Connect as it is now. One that is new starts
 * empty; one that is known keeps what this window has of it; `left` are the
 * ones that are not part of it any more (all of them when this computer
 * left, or never joined).
 */
export function machinesFrom(
  before: Machines,
  info: ConnectInfo | null,
  remembered: (machine: string) => {
    project: string | null;
    recent: readonly string[];
    noProject?: boolean;
    draft?: RememberedDraft;
  } = () => ({
    project: null,
    recent: [],
  }),
): { machines: Record<string, MachineState>; left: string[] } {
  const machines: Record<string, MachineState> = {};
  const others = info === null || info.joined === null ? [] : info.machines.filter((machine) => !machine.here);
  const stopped = info === null ? null : stoppedWhy(info);
  for (const said of others) {
    const known = before[said.id];
    const kept = known === undefined ? remembered(said.id) : null;
    machines[said.id] = {
      ...(known ?? {
        id: said.id,
        accounts: [],
        catalog: [],
        profiles: [],
        defaults: null,
        elsewhere: null,
        ready: false,
        connection: 0,
        draft: mergeDraftWithDefaults(
          null,
          { project: kept?.project ?? null, noProject: kept?.noProject, isolation: "auto" },
          kept?.draft ?? {},
        ),
        recent: kept?.recent ?? [],
      }),
      name: said.name,
      online: said.online,
      reach: said.reach,
      why: said.why,
      copy: said.copy,
      closed: said.closed,
      reading: said.reading,
      stopped,
      // What its engine said itself (once it was asked) is newer than what Connect passes on.
      version: said.version !== "" ? said.version : (known?.version ?? ""),
      capabilities: known?.ready === true && said.capabilities.length === 0 ? known.capabilities : said.capabilities,
    };
  }
  return { machines, left: Object.keys(before).filter((id) => !(id in machines)) };
}

/** Whether this computer has joined a Connect that has another computer in it. */
export function hasOthers(machines: Machines): boolean {
  for (const _id in machines) return true;
  return false;
}

// ───────────────────────── the thread list ─────────────────────────

/** The list's choices: every thread, this computer's, or one other computer's (its id). */
export const ALL = "all";
export const HERE = "here";

/** What this computer is called in lists and pickers. */
export const THIS_PC = "This PC";

export interface FilterChoice {
  id: string;
  label: string;
  /** What hovering it says. */
  title: string;
  /** Set for a computer that is off or cannot be reached. */
  away: boolean;
}

/**
 * The row of choices over the thread list; empty when there is no other
 * computer. `standIn`, on a phone only: the name of the computer that stands
 * in for it (its threads are the ones "here"), `null` while none does.
 */
export function filterChoices(connect: ConnectInfo | null, machines: Machines, standIn?: string | null): FilterChoice[] {
  const others = Object.values(machines);
  if (connect === null || connect.joined === null || others.length === 0) return [];
  const here: FilterChoice[] =
    standIn === undefined
      ? [{ id: HERE, label: THIS_PC, title: `This computer (${connect.joined.name})`, away: false }]
      : standIn === null
        ? []
        : [{ id: HERE, label: standIn, title: `The threads on ${standIn}`, away: false }];
  return [
    { id: ALL, label: "All", title: "The threads of all your computers", away: false },
    ...here,
    ...others.map((machine) => ({
      id: machine.id,
      label: machine.name,
      title: awayShort(machine) ?? `The threads on ${machine.name}`,
      away: awayShort(machine) !== null,
    })),
  ];
}

/** The choice that is in force: one that does not exist (any more) means all. */
export function filterNow(wanted: string, machines: Machines): string {
  if (!hasOthers(machines)) return ALL;
  return wanted === HERE || wanted in machines ? wanted : ALL;
}

/** The threads the list shows under a choice. */
export function threadsShown(threads: Threads, home: Homes, filter: string): Threads {
  if (filter === ALL) return threads;
  const wanted = filter === HERE ? null : filter;
  return Object.fromEntries(Object.entries(threads).filter(([id]) => (home[id] ?? null) === wanted));
}

export interface ThreadMark {
  /** The name of the computer the thread is on. */
  name: string;
  /** Why it is greyed: its computer is off or cannot be reached. `null`: it is not. */
  away: string | null;
}

/**
 * The mark a thread of another computer carries in the list; `null` for one
 * of this computer. `standIn`, on a phone only: the machine that stands in,
 * whose threads are marked with its name too (a phone has no "this computer").
 */
export function markFor(thread: string, home: Homes, machines: Machines, standIn: Away | null = null): ThreadMark | null {
  const machine = machines[home[thread] ?? ""] ?? (thread in home ? undefined : (standIn ?? undefined));
  return machine === undefined ? null : { name: machine.name, away: awayShort(machine) };
}

/**
 * The computer a group of the list (one project folder) belongs to, for
 * starting another thread there: `null` is this computer.
 */
export function groupMachine(threads: readonly string[], home: Homes): string | null {
  const first = threads[0] === undefined ? null : (home[threads[0]] ?? null);
  return threads.every((thread) => (home[thread] ?? null) === first) ? first : null;
}

// ───────────────────────── the sentences ─────────────────────────

type Away = Pick<MachineState, "name" | "reach" | "online" | "why"> & {
  stopped?: string | null;
  reading?: MachineInfo["reading"];
  closed?: boolean;
};

/** Whether this window reads Connect's copy of that computer's conversations right now (it is off, or closed). */
export function readsCopy(machine: Pick<Away, "reading"> | null | undefined): boolean {
  return machine?.reading === "copy";
}

/** Whether requests reach something there right now: its engine, or Connect's copy of it. */
export function lineUp(machine: Pick<Away, "reach" | "reading">): boolean {
  return machine.reach === "up" || machine.reading === "copy";
}

/** What a computer whose copy is read is, in a few words: off, or closed to other devices. */
const copyState = (machine: Away) =>
  machine.closed === true ? `${machine.name} is closed to other devices right now.` : `${machine.name} is off.`;

/** Said when the connection has stopped and the program gave no reason. */
export const STOPPED = "This computer is not connected to your Connect any more.";

/**
 * Why this window's connection to Connect has stopped for good; `null`
 * while it is up, or only down for the moment (Octet keeps trying then).
 */
export function stoppedWhy(info: Pick<ConnectInfo, "state" | "why">): string | null {
  return info.state === "stopped" ? (info.why ?? "").trim() || STOPPED : null;
}

/** The reason alone, when nothing is being tried any more. */
const stoppedFor = (machine: Away): string | null => machine.stopped ?? null;

/**
 * `off`, `unreachable`, `copy` (Connect's copy of its conversations is read:
 * it is off, or closed to other devices), or `null` for a computer that is
 * reached.
 */
export function awayKind(machine: Away): "off" | "unreachable" | "copy" | null {
  if (machine.reading === "copy") return "copy";
  if (machine.reach === "off" || !machine.online) return "off";
  return machine.reach === "up" ? null : "unreachable";
}

/** In a few words, for a tooltip. */
export function awayShort(machine: Away): string | null {
  const kind = awayKind(machine);
  if (kind === null) return null;
  const stopped = stoppedFor(machine);
  if (stopped !== null) return stopped;
  if (kind === "copy") return `${copyState(machine)} You are reading what Connect kept of its conversations.`;
  return kind === "off" ? `${machine.name} is off.` : `${machine.name} cannot be reached right now.`;
}

/**
 * The quiet line at the top of a conversation read from Connect's copy;
 * `null` while the computer itself answers (or nothing does).
 */
export function copyLine(machine: Away): string | null {
  if (awayKind(machine) !== "copy") return null;
  return machine.closed === true
    ? `${machine.name} is closed to other devices right now. You can read this conversation.`
    : `${machine.name} is off. You can read this conversation; to continue it, switch ${machine.name} on — or continue it on another computer.`;
}

/** After the name of a file of a conversation read from Connect's copy: the file itself is there, not in the copy. */
export function fileElsewhere(machine: Away): string {
  return machine.closed === true ? `(on ${machine.name}, which is closed to other devices)` : `(on ${machine.name}, which is off)`;
}

/** The reason Connect gave, when it says more than "cannot be reached". */
function reason(machine: Away): string {
  const why = (machine.why ?? "").trim();
  return why === "" || /cannot be reached|not connected right now/i.test(why) ? "" : ` ${why}`;
}

/** Above the message box of a thread on that computer. */
export function awayInThread(machine: Away): string | null {
  const kind = awayKind(machine);
  if (kind === null) return null;
  const stopped = stoppedFor(machine);
  if (stopped !== null) return stopped;
  if (kind === "copy") {
    return machine.closed === true
      ? `${machine.name} is closed to other devices right now, so no message can be sent to it from here.`
      : `${machine.name} is off. To send a message here, it has to be on.`;
  }
  return kind === "off"
    ? `${machine.name} is off. You can read what is here; to continue it has to be on.`
    : `${machine.name} cannot be reached right now. Octet keeps trying.${reason(machine)}`;
}

/** In the thread list, for a computer whose threads this window never received. */
export function awayInList(machine: Away): string | null {
  const kind = awayKind(machine);
  // (Connect's copy is being read: its threads are on their way.)
  if (kind === null || kind === "copy") return null;
  const stopped = stoppedFor(machine);
  if (stopped !== null) return stopped;
  return kind === "off"
    ? `${machine.name} is off. Its threads show when it is on.`
    : `${machine.name} cannot be reached right now. Its threads show when it can be.${reason(machine)}`;
}

/** In place of a conversation that never arrived in this window. */
export function awayConversation(machine: Away): string | null {
  const kind = awayKind(machine);
  // (Connect's copy is being read: the conversation is on its way.)
  if (kind === null || kind === "copy") return null;
  const stopped = stoppedFor(machine);
  if (stopped !== null) return stopped;
  return kind === "off"
    ? `${machine.name} is off. This conversation shows when it is on.`
    : `${machine.name} cannot be reached right now. This conversation shows when it can be.`;
}

export const lookOnly = (name: string) => `This device may only look at ${name}.`;
export const noAttaching = (name: string) =>
  `Octet on ${name} needs an update before files can be attached to a thread there.`;
export const needsUpdateForFolders = (name: string) =>
  `Octet on ${name} needs an update before threads can be started there from here.`;

// ───────────────────────── what is offered ─────────────────────────

export interface Offered {
  /**
   * What only makes sense on the thread's own computer: opening its folder,
   * opening a file with a program of this computer, attaching files, showing
   * the pictures of the conversation.
   */
  here: boolean;
  /** Anything that changes something there (a device that may only look is offered none of it). */
  change: boolean;
  /** A message can be sent right now. */
  send: boolean;
}

/** What is offered for a thread: `machine` is the computer it is on, `null` for this one. */
export function offeredFor(machine: Away | null | undefined, rights: ConnectInfo["rights"]): Offered {
  if (machine === null || machine === undefined) return { here: true, change: true, send: true };
  // Connect's copy only reads: nothing that changes the thread is offered while it is read.
  const change = rights !== "look" && !readsCopy(machine);
  return { here: false, change, send: change && awayKind(machine) === null };
}

/**
 * The other computers a new thread can be started on from here: those that
 * are reached, and none for a device that may only look.
 */
export function runChoices(connect: ConnectInfo | null, machines: Machines): MachineState[] {
  if (connect === null || connect.joined === null || connect.rights === "look") return [];
  return Object.values(machines).filter((machine) => awayKind(machine) === null);
}

// ───────────────────────── Settings → Connect, in words ─────────────────────────

/** This window's connection to Connect: `ok`, `trying` (Octet keeps at it) or `stopped`. */
export function connectionWords(info: Pick<ConnectInfo, "state" | "why"> & { hub?: boolean }): {
  kind: "ok" | "trying" | "stopped";
  text: string;
  /** The reason, when there is one to give. */
  detail: string | null;
  /** What to do about it, when Octet is not trying any more. */
  todo: string | null;
} {
  const why = (info.why ?? "").trim() || null;
  if (info.state === "up") return { kind: "ok", text: "Connected", detail: null, todo: null };
  if (info.state === "connecting") return { kind: "trying", text: "Connecting…", detail: why, todo: null };
  if (info.state === "down") return { kind: "trying", text: "Trying again…", detail: why, todo: null };
  if (info.state === "waiting") return { kind: "trying", text: "Waiting to be let in", detail: null, todo: null };
  // (The computer Connect itself runs on has no leaving to offer below.)
  return { kind: "stopped", text: "Not connected", detail: why, todo: info.hub === true ? null : JOIN_AGAIN };
}

/** Under the reason, once this window's connection has stopped for good. */
export const JOIN_AGAIN = "To join again, leave this Connect below and join with a new link.";

/**
 * One computer of the Connect in a line. Once this window's connection has
 * stopped for good (`stopped`), what was last known is not shown as current:
 * neither on nor off, only the version of Octet that was there.
 */
export function machineWords(
  machine: Pick<MachineInfo, "online" | "version" | "last_seen" | "here" | "reach" | "why"> &
    Partial<Pick<MachineInfo, "copy" | "closed">>,
  stopped: boolean,
  now = Date.now(),
): string {
  const parts: string[] = [];
  const closed = machine.online && machine.closed === true && !machine.here;
  if (!stopped) parts.push(closed ? "Closed to other devices" : machine.online ? "On" : "Off");
  if (machine.version !== "") parts.push(`Octet ${machine.version}`);
  if (stopped) return parts.join(" · ");
  if (!machine.online && machine.last_seen !== null) parts.push(`last seen ${ago(machine.last_seen, now)}`);
  // (While it answers itself, Connect's copy does not matter.)
  if (machine.copy === true && !machine.here && (!machine.online || closed)) parts.push("its conversations can be read");
  if (!machine.here && machine.online && !closed && machine.reach !== "up") parts.push(machine.why ?? "cannot be reached right now");
  return parts.join(" · ");
}

/** The tag of the computer Connect itself runs on; `null` for every other device. `own`: this computer's id. */
export function hubTag(device: Pick<ConnectDevice, "id" | "hub">, own: string): string | null {
  if (device.hub !== true) return null;
  return device.id === own ? "Connect runs here" : "Connect runs there";
}

/**
 * Whether *Remove* is offered for a device: only to a device that may do
 * everything, never for this computer (it leaves instead), and never for the
 * computer Connect itself runs on.
 */
export function removable(device: Pick<ConnectDevice, "id" | "hub">, own: string, rights: ConnectInfo["rights"]): boolean {
  return rights === "everything" && device.id !== own && device.hub !== true;
}

/**
 * What stands in the name field of *Join your Connect*: what was typed
 * there, and until something is, this computer's own name as the program
 * says it (`null` typed: nothing yet).
 */
export function nameOffered(typed: string | null, info: { computer_name?: string } | null): string {
  return typed ?? info?.computer_name ?? "";
}

/** One device of the Connect in a line: what it is, what it may do, and when it was there. */
export function deviceWords(
  device: Pick<ConnectDevice, "machine" | "rights" | "online" | "last_seen" | "waiting">,
  now = Date.now(),
): string {
  const what = device.machine ? "Runs threads" : "Only a window";
  // One that waits to be let in: what it asks for, and its code to check.
  if (device.waiting != null) {
    const asks = device.waiting.already_in === true
      ? "may only look, asks to do everything"
      : device.waiting.rights === "look"
        ? "asks only to look"
        : "asks to do everything";
    return `${what} · ${asks} · waiting to be let in, code ${device.waiting.code}`;
  }
  const may = device.rights === "look" ? "may only look" : "may do anything";
  const seen = device.online
    ? "connected now"
    : device.last_seen !== null
      ? `last seen ${ago(device.last_seen, now)}`
      : "not connected";
  return `${what} · ${may} · ${seen}`;
}

/**
 * A thread as it is shown while Connect's copy of its computer is read: one
 * that was working when its computer went off is not shown working (a
 * closed computer is on, and its threads do work).
 */
export function shownAsRead(thread: ThreadSnapshot, machine: Pick<Away, "reading" | "closed"> | undefined): ThreadSnapshot {
  if (!readsCopy(machine) || machine?.closed === true) return thread;
  const { status } = thread.meta;
  if (status !== "running" && status !== "waiting_approval") return thread;
  return { ...thread, meta: { ...thread.meta, status: "idle" } };
}

// ───────────────────────── searching all computers ─────────────────────────

/** A place the words of a search were found, with the computer it was found on (`null`: this one). */
export interface FoundHit extends SearchHit {
  machine: string | null;
}

/** What a search of the computers has found so far. */
export interface Found {
  /** Newest first, of every computer that has answered. */
  hits: FoundHit[];
  /** One sentence for each computer that could not be searched. */
  failed: string[];
  /** How many computers have not answered yet. */
  waiting: number;
}

/** The computers a search asks under the list's choice: this one (`here`) and the others it names. */
export function searchedBy(filter: string, machines: Machines): { here: boolean; others: MachineState[] } {
  if (filter === HERE) return { here: true, others: [] };
  if (filter !== ALL && filter in machines) return { here: false, others: [machines[filter]!] };
  return { here: true, others: Object.values(machines) };
}

/** Said under the hits for a computer that could not be searched; `why` as it was said, or why it was not asked. */
export function notSearched(machine: Away, why?: string): string {
  const said = (why ?? "").trim();
  if (said !== "") return `${machine.name} could not be searched: ${said}`;
  const stopped = stoppedFor(machine);
  if (stopped !== null) return `${machine.name} could not be searched: ${stopped}`;
  return awayKind(machine) === "off"
    ? `${machine.name} could not be searched: it is off, and Connect has no copy of its conversations.`
    : `${machine.name} could not be searched: it cannot be reached right now.`;
}

/** Hits of several computers in one list, newest first (of the same moment, in the order they came). */
export function mergeHits(parts: readonly (readonly FoundHit[])[]): FoundHit[] {
  const all = parts.flatMap((part, at) => part.map((hit, index) => ({ hit, at, index, when: Date.parse(hit.ts) || 0 })));
  all.sort((a, b) => b.when - a.when || a.at - b.at || a.index - b.index);
  return all.map((entry) => entry.hit);
}

// ───────────────────────── folders of another computer ─────────────────────────

/** A folder inside a folder, written the way that computer writes paths. */
export function folderInside(path: string, name: string): string {
  const slash = path.includes("\\") || /^[A-Za-z]:/.test(path) ? "\\" : "/";
  return path.endsWith("/") || path.endsWith("\\") ? path + name : path + slash + name;
}
