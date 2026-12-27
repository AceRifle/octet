// Settings → Connect, "What your computers share": the shared set of the
// user's computers in words. Kept apart from the screens so it can be tested.

import type { Account, ConnectInfo, Settings, SharedHere, SharedNote, SharedOverview } from "./types";

type Item = SharedOverview["items"][number];
type Kept = SharedOverview["kept"][number];

/** How this computer stands with the others, in one line; `null` while its link has not said. */
export function standingWords(shared: SharedHere | null): string | null {
  if (shared === null) return null;
  if (shared.state === "in_step") return "In step with your other computers.";
  if (shared.state === "catching_up") return "Catching up.";
  const why = (shared.why ?? "").trim().replace(/\.$/, "");
  return why === "" ? "This computer does not take part." : `This computer does not take part: ${why}.`;
}

/** Where the key for the sealed secrets is, in one line; `null` while this computer does not take part. */
export function secretsWords(secrets: ConnectInfo["secrets"]): string | null {
  if (secrets === "has_key") return "API keys and tool servers are shared sealed; this computer has the key.";
  if (secrets === "waiting") {
    return "API keys and tool servers are shared sealed; this computer is waiting for the key from another of your computers.";
  }
  return null;
}

/** The kinds that are counted, in the order they are named, each as one and as many. */
const COUNTED: { kind: string; one: string; many: string }[] = [
  { kind: "profile", one: "Model Profile", many: "Model Profiles" },
  { kind: "skill", one: "skill", many: "skills" },
  { kind: "agent", one: "agent", many: "agents" },
  { kind: "command", one: "command", many: "commands" },
  { kind: "rules", one: "", many: "" },
  { kind: "setting", one: "switch", many: "switches" },
  { kind: "account", one: "API-key account", many: "API-key accounts" },
  { kind: "tool_server", one: "tool server", many: "tool servers" },
];

/**
 * What is shared, counted in plain words: "3 Model Profiles, 5 skills, the
 * working rules, 1 tool server". Removed items are not counted, nor the
 * lists of who is signed in where (those are listed, never shared).
 */
export function countWords(items: readonly Item[]): string {
  const parts: string[] = [];
  for (const { kind, one, many } of COUNTED) {
    const count = items.filter((item) => item.kind === kind && !item.deleted).length;
    if (count === 0) continue;
    parts.push(kind === "rules" ? "the working rules" : `${count} ${count === 1 ? one : many}`);
  }
  return parts.length === 0 ? "Nothing yet." : parts.join(", ");
}

/** The shared switches, by the names the set gives them. */
const SWITCHES: Record<string, string> = {
  failover: "the switch “Carry on with the next account”",
  failover_return_to_primary: "Return to primary model after limit reset",
  notifications: "the switch “Notifications”",
  alert_prefs: "your notification preferences",
  keep_awake: "the switch “Keep the computer awake”",
  keep_awake_on_ac_only: "the switch “Only while plugged into power”",
  sub_agents: "the switch “Sub-agents”",
  house_rules: "the switch “Give every AI Octet's working rules”",
  agent_models: "the models your agents run on",
  router_tiers: "your sub-agent model tiers",
  disabled_skills: "which skills are switched off",
  disabled_mcp_servers: "which tool servers are switched off",
  voice_words: "your own words for dictation",
  voice_language: "your dictation language",
  voice_languages: "the languages you speak",
  voice_cleanup: "the switch “Clean up dictated grammar and spelling”",
  guard: "the switch “Guard against catastrophic commands”",
  wait_for_reset: "the switch “Carry on by itself after a limit or a lost connection”",
  longest_wait: "the setting “Longest wait”",
  written_names: "the switch “Written names and suggestions”",
  claude_keeps_memory: "the switch “Claude Code keeps its memory when going back”",
  codex_shared: "the switch “Share conversations between Codex accounts”",
  provider_updates: "the switch “Look for new versions of AI programs”",
  auto_update_providers: "Update AI programs automatically after 24 hours",
  auto_update: "the switch “Update Octet automatically”",
  removed_builtins: "which built-in agents, skills and commands are hidden",
  auto_compact_percent: "the setting “Auto-compact at context fullness”",
  auto_compact_by_provider: "per-program auto-compact overrides",
  finish_sound: "the switch “Sound when a thread finishes”",
  enter_steers: "the switch “Enter steers”",
  shortcuts: "your keyboard shortcuts",
  diff_layout: "the diff layout preference",
  list_arrange: "the thread list ordering",
  show_archived: "whether archived threads are shown",
  search_archived: "whether search includes archived threads",
  fast_steer: "the switch “Fast steer interrupts running tools”",
  github_owner_rules: "your GitHub owner account rules",
  side_question_target: "your default model for side questions",
  favorite_models: "your favorite models",
  resize_images: "the switch “Resize large pasted images”",
  tool_search_api: "the switch “Load tools on demand for API-key accounts”",
  claude_tool_search: "the switch “Always defer MCP tools in Claude Code”",
  mcp_tool_gateway: "the switch “On-demand tool gateway for other AI programs”",
};

/** Every shared setting name and its plain-language label, for per-machine override controls. */
export const SHARED_SETTINGS: readonly { name: string; label: string }[] = Object.entries(SWITCHES).map(
  ([name, label]) => ({ name, label }),
);

/** The locally overridden shared setting names, with one toggled (`local`) and nothing else changed. */
export function localOverridesWith(list: readonly string[] | undefined, name: string, local: boolean): string[] {
  const others = (list ?? []).filter((entry) => entry !== name);
  return local ? [...others, name].sort((a, b) => a.localeCompare(b)) : others;
}

/**
 * Plain-language summary banner for locally overridden shared settings, or
 * `null` when this computer follows every shared setting.
 */
export function overrideDriftSummary(overrides: readonly string[] | undefined, whereLabel: string): string | null {
  const count = (overrides ?? []).filter((entry) => entry.trim() !== "").length;
  if (count === 0) return null;
  const where = whereLabel.trim() === "" ? "this computer" : whereLabel.trim();
  return count === 1
    ? `1 setting differs on ${where} from your shared Connect settings.`
    : `${count} settings differ on ${where} from your shared Connect settings.`;
}

/**
 * Build the `SetSettings` patch for "Push to all computers": removes `name`
 * from `local_setting_overrides` AND explicitly carries this machine's current
 * local value for `name` so the engine saves both atomically and broadcasts
 * `SharedChanged` to Connect.
 */
export function pushOverridePatch(settings: Settings, name: string): Partial<Settings> {
  const patch: Partial<Settings> = {
    local_setting_overrides: localOverridesWith(settings.local_setting_overrides, name, false),
  };
  if (name === "voice_words") {
    patch.voice = { ...(settings.voice ?? { words: [] }), words: [...(settings.voice?.words ?? [])] };
    return patch;
  }
  if (name === "voice_language") {
    patch.voice = { ...(settings.voice ?? { words: [] }), language: settings.voice?.language ?? null };
    return patch;
  }
  if (!Object.prototype.hasOwnProperty.call(SWITCHES, name)) return patch;
  const key = name as keyof Settings;
  const current = settings[key];
  if (current === undefined) return patch;
  const copy = Array.isArray(current)
    ? [...current]
    : current !== null && typeof current === "object"
      ? { ...current }
      : current;
  (patch as Record<string, unknown>)[name] = copy;
  return patch;
}

/** What an item is, in a few words: "the skill review". `accounts`: to name an API-key account by its label. */
export function itemWords(item: { kind: string; name: string }, accounts: readonly Account[] = []): string {
  switch (item.kind) {
    case "profile":
      return `the Model Profile ${item.name}`;
    case "skill":
      return `the skill ${item.name}`;
    case "agent":
      return `the agent ${item.name}`;
    case "command":
      return `the command /${item.name}`;
    case "rules":
      return "the working rules";
    case "setting":
      return SWITCHES[item.name] ?? `the setting ${item.name}`;
    case "account": {
      const label = accounts.find((account) => account.id === item.name)?.label;
      return label !== undefined && label !== "" ? `the API-key account ${label}` : "an API-key account";
    }
    case "tool_server":
      return `the tool server ${item.name}`;
    case "signed_in":
      // (Its name is a computer's id and an account's id: never shown.)
      return "what a computer says it is signed in to";
    default:
      return `${item.kind} ${item.name}`;
  }
}

const pad = (value: number) => String(value).padStart(2, "0");
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** When, the way a person says it: "today 14:02", "yesterday 09:15", "12 Nov 14:02" (in this computer's time). */
export function whenWords(at: string, now = Date.now()): string {
  const when = new Date(at);
  if (Number.isNaN(when.getTime())) return "";
  const time = `${pad(when.getHours())}:${pad(when.getMinutes())}`;
  const day = (date: Date) => `${date.getFullYear()}-${date.getMonth()}-${date.getDate()}`;
  const today = new Date(now);
  const yesterday = new Date(now);
  yesterday.setDate(yesterday.getDate() - 1);
  if (day(when) === day(today)) return `today ${time}`;
  if (day(when) === day(yesterday)) return `yesterday ${time}`;
  const year = when.getFullYear() === today.getFullYear() ? "" : ` ${when.getFullYear()}`;
  return `${when.getDate()} ${MONTHS[when.getMonth()]}${year} ${time}`;
}

/** The ten newest changes, each in a line: "the skill review — from PC, today 14:02"; a removal says so. */
export function changedLast(items: readonly Item[], accounts: readonly Account[] = [], now = Date.now()): string[] {
  return items
    .filter((item) => COUNTED.some((counted) => counted.kind === item.kind))
    .map((item, index) => ({ item, index, at: Date.parse(item.at) || 0 }))
    .sort((a, b) => b.at - a.at || a.index - b.index)
    .slice(0, 10)
    .map(({ item }) => {
      const when = whenWords(item.at, now);
      const who = item.deleted ? `removed by ${item.by}` : `from ${item.by}`;
      return `${itemWords(item, accounts)} — ${who}${when === "" ? "" : `, ${when}`}`;
    });
}

/** Above the versions kept beside an item, in plain words. */
export const KEPT_LEAD =
  "Two of your computers changed the same thing while they were apart. The later change is in use on all of them; the other version is kept here until you choose.";

/** The question "Drop it" asks once. */
export const DROP_QUESTION = "Drop this version? It cannot be brought back.";

/** One kept version, in words: what it is, whose and when, and what it lost to. */
export function keptWords(
  kept: Kept,
  items: readonly Item[],
  accounts: readonly Account[] = [],
  now = Date.now(),
): { what: string; whose: string; lost: string } {
  const when = whenWords(kept.at, now);
  const whose = `from ${kept.by}${when === "" ? "" : `, ${when}`}`;
  // Its computer had just joined, and what the others had was there first
  // (a newcomer never overrides): Connect says so. A version kept by a
  // Connect from before it said so is guessed at: the newer one that still lost.
  const head = items.find((item) => item.kind === kept.kind && item.name === kept.name);
  const newcomer =
    typeof kept.newcomer === "boolean"
      ? kept.newcomer
      : head !== undefined && Date.parse(kept.at) > Date.parse(head.at);
  const lost = newcomer
    ? `${kept.by} met your other computers for the first time; ${kept.lost_to}'s version was there first`
    : kept.lost_to_deletion
      ? `${kept.lost_to} removed it later`
      : `${kept.lost_to} changed it later`;
  return { what: itemWords(kept, accounts), whose, lost };
}

/** What could not be shared from here, or taken in here, each in a line with the program's own sentence. */
export function notSharedWords(shared: SharedHere | null, accounts: readonly Account[] = []): string[] {
  if (shared === null) return [];
  const line = (note: SharedNote, how: string) => `${itemWords(note, accounts)} — ${how}${note.why.trim()}`;
  return [
    ...shared.unfit.map((note) => line(note, "")),
    ...shared.failed.map((note) => line(note, "arrived, but could not be taken in here: ")),
    ...shared.refused.map((note) => line(note, "changed here, but Connect did not take it: ")),
  ];
}

/** Whether this device may pick or drop kept versions (one that may only look sees them, without buttons). */
export function mayChoose(rights: ConnectInfo["rights"]): boolean {
  return rights === "everything";
}

// ───────────────────────── skills and tool servers ─────────────────────────

/** The tag of a skill that stays on this computer because it is too big to share. */
export const TOO_BIG_TAG = "not shared — too big";
/** What hovering the tag says: the limits (as Connect has them: 1 MiB, 200 files). */
export const TOO_BIG_ABOUT =
  "Only skills of up to 1 MB in all, in up to 200 files, are shared with your other computers. This one stays on this computer.";

/** Over the list of tool servers, while this computer takes part in what the computers share. */
export const TOOL_SERVERS_SEALED = "Your tool servers and their keys are the same on all your computers. They travel sealed.";

/** Whether this computer takes part in what the user's computers share (it joined, and its link has not said it does not). */
export function takesPart(connect: Pick<ConnectInfo, "joined" | "shared"> | null): boolean {
  return connect?.joined != null && connect.shared !== null && connect.shared.state !== "off";
}

/** Whether a tool server's "Only on this computer" switch is offered: on a computer of a Connect that runs threads. */
export function offersLocalSwitch(connect: Pick<ConnectInfo, "joined"> | null): boolean {
  return connect?.joined?.machine === true;
}

/** The switch of a tool server, and what it says. */
export const LOCAL_ONLY = "Only on this computer";
export const LOCAL_ONLY_ABOUT = "Kept here: your other computers do not get it.";

/** The servers kept on this computer only, with one switched (`local`) and nothing else changed. */
export function localServersWith(list: readonly string[] | undefined, name: string, local: boolean): string[] {
  const others = (list ?? []).filter((entry) => entry !== name);
  return local ? [...others, name].sort((a, b) => a.localeCompare(b)) : others;
}
