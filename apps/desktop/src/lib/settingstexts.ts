// The words of Settings, one table per section: each setting's title and the
// sentence under it, and the section's sub-headings. The sections draw their
// rows from these tables and the search of Settings (`settingssearch.ts`) is
// built from the same tables, so what can be found is what is on the page.
//
// A new setting: add it to its section's table here, and draw it with
// `<Row text={TABLE.id}>` (or `RowText`) in its section. Nothing else is needed
// for the search to find it, and to open the section at it and mark it.

import type { IconName } from "../components/ui";
import { ALERT_CONTROLS } from "./alertcontrols";
import { CARRY_ON, LONGEST_ABOUT, LONGEST_TITLE, WAIT_ABOUT, WAIT_TITLE } from "./carryon";
import { CODEX_SHARED, CODEX_SHARED_ABOUT, CODEX_SHARED_TITLE } from "./codexshared";
import { GUARD_ABOUT, GUARD_TITLE } from "./guard";
import { KEEPS_ABOUT, KEEPS_MEMORY, KEEPS_TITLE } from "./keepsmemory";
import { LIBRARY_EDIT } from "./libraryedit";
import { STAY_CONNECTED, STAY_CONNECTED_ABOUT } from "./phone";
import {
  AUTO_UPDATE_PROVIDERS_ABOUT,
  AUTO_UPDATE_PROVIDERS_TITLE,
  PROVIDER_UPDATES,
  PROVIDER_UPDATES_ABOUT,
  PROVIDER_UPDATES_TITLE,
} from "./providerupdates";
import {
  AUTO_UPDATE_ABOUT,
  AUTO_UPDATE_TITLE,
  OTHER_COMPUTERS_ABOUT,
  OTHER_COMPUTERS_TITLE,
  SELF_UPDATE,
} from "./selfupdate";
import { ENTER_STEERS_ABOUT, ENTER_STEERS_TITLE } from "./queue";
import { ADD_SECRET, SECRETS, SECTION_ABOUT as SECRETS_ABOUT, SECTION_TITLE as SECRETS_TITLE } from "./secrets";
import { COMPUTER_CAP } from "./computer";
import type { SettingsTab } from "./store";
import {
  CLAUDE_TOOL_SEARCH_ABOUT,
  CLAUDE_TOOL_SEARCH_TITLE,
  MCP_TOOL_GATEWAY_ABOUT,
  MCP_TOOL_GATEWAY_TITLE,
  TOOL_SEARCH,
  TOOL_SEARCH_API_ABOUT,
  TOOL_SEARCH_API_TITLE,
  TOOL_SEARCH_HEADING,
  TOOL_SEARCH_HEADING_ABOUT,
} from "./toolsearch";
import { WRITTEN_ABOUT, WRITTEN_TEXTS, WRITTEN_TITLE } from "./written";

/** The sections of Settings, in their order (the command palette lists them too). */
export const SECTIONS: { id: SettingsTab; label: string; icon: IconName }[] = [
  { id: "general", label: "General", icon: "settings" },
  { id: "shortcuts", label: "Shortcuts", icon: "keyboard" },
  { id: "voice", label: "Voice", icon: "mic" },
  { id: "accounts", label: "Accounts", icon: "user" },
  { id: "usage", label: "Usage", icon: "chart" },
  { id: "profiles", label: "Model Profiles", icon: "layers" },
  { id: "skills", label: "Skills and rules", icon: "book" },
  { id: "tools", label: "Tool servers", icon: "plug" },
  { id: "secrets", label: SECRETS_TITLE, icon: "key-round" },
  { id: "computer", label: "Computer Use", icon: "monitor" },
  { id: "agents", label: "Agents", icon: "agent" },
  { id: "connect", label: "Connect", icon: "link" },
  { id: "updates", label: "Updates", icon: "download" },
];

/** A section's name. */
export function sectionLabel(tab: SettingsTab): string {
  return SECTIONS.find((entry) => entry.id === tab)?.label ?? "Settings";
}

/** One row of a section, or one of its sub-headings. */
export interface SettingText {
  /** The section it is in. */
  tab: SettingsTab;
  /** Its name in the table; with the section, where it is on the page (`settingTarget`). */
  id: string;
  title: string;
  /** The sentence under the title (a sub-heading's note under it, or ""). */
  about: string;
  /** A sub-heading rather than a setting. */
  heading?: true;
  /** What a phone says instead; on a phone every text goes through `say` (it names the computer that stands in). */
  phone?: { title?: string; about?: string };
  /** Drawn only by an engine that has this capability. */
  needs?: string;
  /** Drawn only at the computer itself, or only on a phone. */
  only?: "computer" | "phone";
  /** Further words it is found by. */
  words?: string;
}

type Entry = Omit<SettingText, "tab" | "id">;

/** A section's table: each entry learns its section and its name. */
function table<const T extends Record<string, Entry>>(tab: SettingsTab, entries: T): { [K in keyof T]: SettingText } {
  return Object.fromEntries(Object.entries(entries).map(([id, entry]) => [id, { ...entry, tab, id }])) as {
    [K in keyof T]: SettingText;
  };
}

/** Words for the Auto-compact setting controls (kept here per AGENTS.md). */
export const AUTO_COMPACT_TEXTS = {
  off: "Off",
  followDefault: "Follow default",
  byProgramHeading: "Per-program overrides",
  percent: (value: number) => `${value}%`,
} as const;

export const GENERAL = table("general", {
  failover: {
    title: "Carry on with the next account",
    about:
      "When the account in use runs out of usage, a thread continues on your next account of the same provider instead of stopping.",
  },
  failoverReturn: {
    title: "Return to primary model after limit reset",
    about:
      "When a Model Profile thread failed over to a backup row, return to its primary row once the primary account's limit has reset.",
    words: "failover primary return profile reset limit",
  },
  wait: { title: WAIT_TITLE, about: WAIT_ABOUT, needs: CARRY_ON },
  longest: { title: LONGEST_TITLE, about: LONGEST_ABOUT, needs: CARRY_ON },
  notifications: {
    title: "Notifications",
    about: "Tell me when a thread finishes, needs an answer, or has run out of usage.",
  },
  alertPreset: {
    title: "Notification preset",
    about: "Choose a quick preset or customize individual alerts below.",
    needs: ALERT_CONTROLS,
    words: "notifications alerts preset all needs you off",
  },
  alertQuietAtDesktop: {
    title: "Pause phone alerts while active at this computer",
    about: "Hold back alerts on your phone while you are actively using Octet at this computer.",
    needs: ALERT_CONTROLS,
    words: "quiet desktop active phone notifications pause",
  },
  alertFinished: {
    title: "Thread finished",
    about: "Alert when a thread finishes an answer.",
    needs: ALERT_CONTROLS,
    words: "notifications alert finished done",
  },
  alertApproval: {
    title: "Needs your answer / approval",
    about: "Alert when a thread waits for your approval or answer to a question.",
    needs: ALERT_CONTROLS,
    words: "notifications alert approval question permission",
  },
  alertFailed: {
    title: "Stopped with a problem",
    about: "Alert when a thread stops with an error or could not start.",
    needs: ALERT_CONTROLS,
    words: "notifications alert failed error problem",
  },
  alertOutOfUsage: {
    title: "Out of usage / sign-in needed",
    about: "Alert when an account runs out of usage or needs to sign in again.",
    needs: ALERT_CONTROLS,
    words: "notifications alert usage limit quota sign in",
  },
  finish_sound: {
    title: "Sound when a thread finishes",
    about: "Play a short chime when a thread finishes an answer.",
    words: "audio chime ding bell",
  },
  awake: {
    title: "Keep the computer awake",
    about: "The computer does not go to sleep while threads are working.",
    phone: {
      title: "Keep this computer awake",
      about: "This computer does not go to sleep while threads are working.",
    },
    words: "sleep",
  },
  awakeOnAcOnly: {
    title: "Only while plugged into power",
    about: "Let the computer sleep normally when running on battery.",
    phone: {
      title: "Only while this computer is plugged into power",
      about: "Let this computer sleep normally when running on battery.",
    },
    words: "sleep battery ac power laptop",
  },
  subAgents: {
    title: "Sub-agents",
    about: "Let a thread start helpers on other models.",
  },
  written: { title: WRITTEN_TITLE, about: WRITTEN_ABOUT, needs: WRITTEN_TEXTS },
  autoCompact: {
    title: "Auto-compact at context fullness",
    about:
      "Automatically free up memory after a finished turn once a conversation reaches the chosen context fullness.",
    needs: "auto_compact",
    words: "compact memory context fullness threshold percent",
  },
  keepsMemory: { title: KEEPS_TITLE, about: KEEPS_ABOUT, needs: KEEPS_MEMORY },
  codexShared: { title: CODEX_SHARED_TITLE, about: CODEX_SHARED_ABOUT, needs: CODEX_SHARED },
  programUpdates: { title: PROVIDER_UPDATES_TITLE, about: PROVIDER_UPDATES_ABOUT, needs: PROVIDER_UPDATES, only: "computer" },
  autoProgramUpdates: {
    title: AUTO_UPDATE_PROVIDERS_TITLE,
    about: AUTO_UPDATE_PROVIDERS_ABOUT,
    needs: PROVIDER_UPDATES,
    only: "computer",
    words: "automatic provider cli update 24 hours soak claude codex",
  },
  guard: { title: GUARD_TITLE, about: GUARD_ABOUT, needs: "guard" },
  stayOn: {
    title: "Keep Octet running in the background",
    about:
      "Octet's background part normally leaves after half an hour with nothing to do and comes back when it is needed. Switched on, it stays, so this computer can take work at any time.",
    needs: "stay_on",
  },
  enterSteers: { title: ENTER_STEERS_TITLE, about: ENTER_STEERS_ABOUT },
  fastSteer: {
    title: "Fast steer interrupts running tools",
    about:
      "When steering a running Claude Code turn, interrupt active tools right away instead of waiting for the current step to finish.",
    words: "steer interrupt redirect fast claude tools",
  },
  sideQuestionModel: {
    title: "Default model for side questions",
    about:
      "The model and effort used when you open a new side question. Leave on “Follow thread” to use the parent thread's model.",
    needs: "side_question",
    words: "side question model effort default target",
  },
  resizeImages: {
    title: "Resize large pasted images",
    about:
      "Scale pasted or dropped images larger than 2048 px on the longest edge before attaching them to a message.",
    words: "image resize scale compress paste drop attachment 2048",
  },
  thisPhone: { title: "This phone", about: "", heading: true, only: "phone" },
  stayConnected: { title: STAY_CONNECTED, about: STAY_CONNECTED_ABOUT, only: "phone" },
});

export const SHORTCUTS = table("shortcuts", {
  keyboard: {
    title: "Keyboard shortcuts",
    about: "Change or unassign keyboard shortcuts.",
    words:
      "shortcuts keybinds keys hotkeys Ctrl+Tab recent threads send and go next thread jump back to my last message new thread command palette search sidebar settings terminal browser dictation put message aside",
  },
});

export const VOICE = table("voice", {
  transcribeWith: { title: "Transcribe with", about: "Where your speech is turned into text.", words: "dictation off" },
  languages: {
    title: "Languages you speak",
    about:
      "The languages you dictate in. With more than one, Octet suggests speech models that can tell them apart; beside the microphone you can fix one for a while.",
  },
  models: {
    title: "Speech models",
    about: "What turns the sound into text on this computer. Octet uses the one marked “In use”.",
    words: "download",
  },
  ownWords: {
    title: "Your own words",
    about: "Names and terms Octet should recognise, such as Octet, Codex or the names of your projects. One per line.",
  },
  cleanup: {
    title: "Clean up grammar and spelling",
    about:
      "After dictation finishes, tidy punctuation, capitalization and technical terms with a small model. You can undo back to the raw words.",
    needs: "voice_cleanup",
    words: "grammar spelling punctuation tidy polish dictation cleanup",
  },
  microphone: { title: "Microphone", about: "The microphone Octet listens through.", only: "computer" },
  tryIt: { title: "Try it", about: "Say something to hear how well you are understood. It is put into no message." },
});

export const ACCOUNTS = table("accounts", {
  subscriptions: {
    title: "Subscriptions",
    about: "You sign in with the program of the subscription, and Octet works through that program.",
    heading: true,
    words: "sign in install installer program not installed",
  },
  apiKeys: {
    title: "API keys",
    about:
      "A key lets Octet talk to a service's models itself. You get the key from the service's website and pay the service for what you use.",
    heading: true,
  },
  github: {
    title: "GitHub",
    about: "",
    heading: true,
    needs: "github_accounts",
    words: "github account accounts token gh login push pull repository repositories git owner org rules automatic",
  },
});

export const USAGE = table("usage", {
  limitsNow: { title: "Limits right now", about: "", heading: true },
  resetsThisWeek: { title: "Resets this week", about: "", heading: true, words: "timeline schedule reset" },
  used: { title: "What was used", about: "", heading: true, words: "history tokens" },
});

export const SKILLS = table("skills", {
  workingRules: {
    title: "Working rules",
    about: "The working rules are how every AI is asked to go about its work in Octet, whichever model it is.",
    heading: true,
  },
  rulesOn: {
    title: "Give every AI Octet's working rules",
    about: "Switched off, an AI works by its own habits only. New conversations pick up a change.",
  },
  newSkill: {
    title: "New skill",
    about: "Write a skill of your own: when to use it and its instructions.",
    needs: LIBRARY_EDIT,
    words: "add create write",
  },
  ownCommands: {
    title: "Commands",
    about: "A command is a request you saved, so that typing /name in the message box writes it out for the AI.",
    heading: true,
  },
  newCommand: {
    title: "New command",
    about: "Save a request of your own, to type as /name in front of a message.",
    needs: LIBRARY_EDIT,
    words: "add create write",
  },
});

export const AGENTS = table("agents", {
  newAgent: {
    title: "New agent",
    about: "Write a helper of your own: what it does, its instructions and its model.",
    needs: LIBRARY_EDIT,
    words: "add create write sub-agent",
  },
  routerTiers: {
    title: "Model router tiers",
    about: "Named model tiers (for example fast or reasoning) that sub-agents can request as tier/<name>.",
    words: "router tiers sub-agent model alias delegate",
  },
});

export const TOOLS = table("tools", {
  projectAsks: {
    title: "This project wants to start programs of its own. Allow?",
    about: "Nothing from it is started until you allow it; allow it only for a project you trust.",
  },
  experimentalOnDemand: {
    title: TOOL_SEARCH_HEADING,
    about: TOOL_SEARCH_HEADING_ABOUT,
    heading: true,
    needs: TOOL_SEARCH,
    words: "experimental lazy deferred tool search mcp context tokens on demand",
  },
  toolSearchApi: {
    title: TOOL_SEARCH_API_TITLE,
    about: TOOL_SEARCH_API_ABOUT,
    needs: TOOL_SEARCH,
    words: "experimental lazy deferred tool search api anthropic openai defer_loading context tokens",
  },
  claudeToolSearch: {
    title: CLAUDE_TOOL_SEARCH_TITLE,
    about: CLAUDE_TOOL_SEARCH_ABOUT,
    needs: TOOL_SEARCH,
    words: "experimental claude code ENABLE_TOOL_SEARCH lazy deferred mcp context tokens",
  },
  mcpToolGateway: {
    title: MCP_TOOL_GATEWAY_TITLE,
    about: MCP_TOOL_GATEWAY_ABOUT,
    needs: TOOL_SEARCH,
    words: "experimental codex acp antigravity cursor opencode gateway lazy deferred mcp context tokens",
  },
});

export const SECRETS_TEXTS = table("secrets", {
  add: {
    title: ADD_SECRET,
    about: SECRETS_ABOUT,
    needs: SECRETS,
    words: "new api key password token value environment variable",
  },
  passphrase: {
    title: "Passphrase",
    about: "",
    needs: SECRETS,
    words: "lock unlock lock now locked change remove",
  },
});

export const COMPUTER = table("computer", {
  enabled: {
    title: "Allow AI threads to control desktop apps",
    about:
      "Off by default. When on, an AI thread asks your permission per app before reading or controlling its windows. Octet itself, password managers, and system security prompts are permanently excluded.",
    needs: COMPUTER_CAP,
    words: "computer use desktop screen mouse keyboard gui automation",
  },
  mode: {
    title: "Default isolation mode",
    about:
      "Choose whether approved apps run on your desktop, in an isolated virtual desktop, or in a sandboxed desktop backend.",
    needs: COMPUTER_CAP,
    words: "scoped virtual desktop sandbox isolation",
  },
  remote: {
    title: "Allow remote control through Octet Connect",
    about:
      "Off by default. Let your other full-access devices watch and take over Computer Use on this computer. Emergency stop and pause always remain available.",
    needs: COMPUTER_CAP,
    words: "remote connect phone watch take over",
  },
  excludedApps: {
    title: "Extra excluded apps",
    about:
      "App names that Computer Use may never see or control, in addition to Octet, password managers, and system security prompts.",
    needs: COMPUTER_CAP,
    words: "blocklist exclude ignore private apps",
  },
  readiness: {
    title: "Platform readiness and permissions",
    about: "What this computer supports for accessibility trees, window capture, input, and virtual desktops.",
    heading: true,
    needs: COMPUTER_CAP,
  },
  sandbox: {
    title: "Isolated desktop and sandbox",
    about: "Start or stop an isolated virtual desktop or sandbox backend on this computer.",
    heading: true,
    needs: COMPUTER_CAP,
  },
});

export const CONNECT = table("connect", {
  join: {
    title: "Join your Connect",
    about: "On the computer where Connect runs, type octet connect pair and paste the link it prints here.",
  },
  address: { title: "Address", about: "Where your Connect is reached." },
  name: {
    title: "This computer's name there",
    about: "It runs threads your other devices can follow.",
    phone: { title: "This phone's name there", about: "It follows the threads of your computers: it runs none itself." },
  },
  connection: { title: "Connection", about: "This window's line to your Connect." },
  computers: { title: "Computers", about: "The computers of your Connect that run threads.", heading: true },
  devices: {
    title: "Devices",
    about: "Everything that may come into your Connect: computers, and devices that only look in.",
    heading: true,
    words: "phone pair add a device",
  },
  shared: {
    title: "What your computers share",
    about: "Changed on one of your computers, these change on the others too. Who is signed in where stays on each computer.",
    heading: true,
  },
  access: {
    title: "What Connect may do here",
    about: "What your other devices may do on this computer.",
    heading: true,
    only: "computer",
    words: "everything only look keep a copy",
  },
  leaving: { title: "Leaving", about: "", heading: true },
  leave: {
    title: "Leave this Connect",
    about: "This computer is no longer linked to the others. Its threads stay.",
    only: "computer",
  },
});

export const UPDATES = table("updates", {
  version: {
    title: "Octet",
    about: "Octet looks for a new version by itself every few hours.",
    words: "version update check install",
  },
  autoUpdate: {
    title: AUTO_UPDATE_TITLE,
    about: AUTO_UPDATE_ABOUT,
    needs: SELF_UPDATE,
    words: "automatic background self update",
  },
  otherComputers: {
    title: OTHER_COMPUTERS_TITLE,
    about: OTHER_COMPUTERS_ABOUT,
    heading: true,
    words: "connect server remote update all devices",
  },
  removeOctet: { title: "Remove Octet", about: "", heading: true },
  remove: {
    title: "Remove Octet from this computer",
    about: "Takes away the app, the octet command and its shortcuts. You choose whether your chats, accounts and settings go too.",
    words: "uninstall",
  },
});

/** Every section's table (a section without one has only the names of the person's things). */
export const TABLES: Partial<Record<SettingsTab, Record<string, SettingText>>> = {
  general: GENERAL,
  shortcuts: SHORTCUTS,
  voice: VOICE,
  accounts: ACCOUNTS,
  usage: USAGE,
  skills: SKILLS,
  tools: TOOLS,
  secrets: SECRETS_TEXTS,
  computer: COMPUTER,
  agents: AGENTS,
  connect: CONNECT,
  updates: UPDATES,
};

/** Where a row or sub-heading is on the page (its element's id). */
export function settingTarget(text: Pick<SettingText, "tab" | "id">): string {
  return `setting-${text.tab}-${text.id}`;
}

/** The kinds of the person's things Settings shows by name. */
export type ThingKind = "account" | "program" | "profile" | "skill" | "command" | "agent" | "tool" | "computer" | "device";

/** Where one of the person's things is on the page: an account, a profile, a skill, a command, an agent, a tool server, a computer or a device of Connect. */
export function thingTarget(kind: ThingKind, name: string): string {
  return `setting-${kind}-${name.replace(/[^A-Za-z0-9_-]/g, "_")}`;
}

/** Where a section's title is on the page. */
export function sectionTarget(tab: SettingsTab): string {
  return `settings-section-${tab}`;
}

/** What a row says here: at the computer its own words, on a phone the phone's (through `say`). */
export function textOf(
  text: SettingText,
  atComputer: boolean,
  say: (words: string) => string,
): { title: string; about: string } {
  if (atComputer) return { title: say(text.title), about: say(text.about) };
  return { title: say(text.phone?.title ?? text.title), about: say(text.phone?.about ?? text.about) };
}

/** Whether a row is drawn here: by an engine that can, at the computer or on a phone as it says. */
export function textShown(text: SettingText, can: (capability: string) => boolean, atComputer: boolean): boolean {
  if (text.needs !== undefined && !can(text.needs)) return false;
  if (text.only === "computer" && !atComputer) return false;
  if (text.only === "phone" && atComputer) return false;
  return true;
}
