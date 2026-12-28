// A pretend engine with sample data, for working on the screens in a plain
// browser (`npm run dev`). It is never part of the app: `bridge.ts` loads it
// only when the page is not running inside the Octet program.

import { attachmentKind, fileName, imageMime, MAX_ATTACHMENTS, MAX_SAVED_BYTES, TOO_MANY } from "./attachments";
import { MIN_MINUTES, runTitle } from "./automations";
import type { Backend, Handlers } from "./bridge";
import { pageClipboard } from "./clipboard";
import { folderName } from "./format";
import { LIBRARY_EDIT, NAME_RULE, nameKeepsRule, nameTaken } from "./libraryedit";
import { USAGE_CHECK } from "./usagecard";
import { installWay, listedWithout, pretendInstaller } from "./mockinstall";
import { PROVIDER_INSTALL } from "./providerinstall";
import { pretendBrowsers } from "./mockbrowser";
import { pretendSavesFiles } from "./browsermore";
import type {
  Account,
  AccountElsewhere,
  AccountSpend,
  AgentInfo,
  ApiProviderInfo,
  AskedQuestion,
  Attachment,
  Automation,
  CommandInfo,
  ComputerHolder,
  ComputerState,
  ComputerStatus,
  ComputerWindow,
  DiffStep,
  ConnectAsking,
  ConnectDevice,
  ConnectInfo,
  Defaults,
  DiffView,
  EventKind,
  FolderEntry,
  FolderList,
  GithubAccount,
  GithubLogin,
  GithubRepo,
  GithubRepository,
  ImportableChat,
  LibraryAgent,
  LibraryItem,
  LibraryKind,
  McpServerInfo,
  Notification,
  NotificationTap,
  OctetEvent,
  OctetUpdateStatus,
  Profile,
  MergedAll,
  ProjectInfo,
  ProjectWork,
  ThreadWork,
  Origin,
  ProviderCatalog,
  ProviderVersion,
  ProviderInfo,
  PullRequestInfo,
  RateWindow,
  RemovedBuiltins,
  PullRequestState,
  QuestionAnswer,
  Request,
  Response,
  RewindPoint,
  Schedule,
  SearchHit,
  SecretInfo,
  SecretList,
  ServerInfo,
  ServerRule,
  Settings,
  SharedOverview,
  SignInStep,
  SkillInfo,
  SpeechModel,
  TerminalInfo,
  ThreadGit,
  ThreadSnapshot,
  UsageDay,
  UsageHistory,
  UsageTotal,
  VoiceDownload,
  WaitReason,
} from "./types";
import { ADOPT_MESSAGES, ATTACHMENT_MOST, CLEARED_TEXT, COMPACTED_TEXT } from "./types";

const minutesAgo = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();
const inMinutes = (minutes: number) => new Date(Date.now() + minutes * 60_000).toISOString();

const catalog: ProviderCatalog[] = [
  {
    provider: "claude",
    name: "Claude Code",
    models: [
      {
        id: "claude-opus-5-5",
        name: "Opus 5.5",
        description: "Most capable, for hard problems",
        efforts: ["low", "medium", "high"],
        default_effort: "medium",
        options: [{ key: "fast", label: "Fast mode", description: "Quicker answers at a higher usage cost" }],
        is_default: true,
      },
      {
        id: "claude-fable-5-2",
        name: "Fable 5.2",
        description: "Strong reasoning and long-form work",
        efforts: ["low", "medium", "high"],
        default_effort: "medium",
        options: [],
        is_default: false,
      },
      {
        id: "claude-mythos-5-2",
        name: "Mythos 5.2",
        description: "Latest Mythos model",
        efforts: ["low", "medium", "high"],
        default_effort: "medium",
        options: [],
        is_default: false,
      },
      {
        id: "claude-mythos-5-1",
        name: "Mythos 5.1",
        description: "Previous Mythos generation",
        efforts: ["low", "medium", "high"],
        default_effort: "medium",
        options: [],
        is_default: false,
      },
      {
        id: "claude-sonnet-5-5",
        name: "Sonnet 5.5",
        description: "Fast and capable, for everyday work",
        efforts: ["low", "medium", "high"],
        default_effort: "medium",
        options: [],
        is_default: false,
      },
      {
        id: "claude-haiku-5-5",
        name: "Haiku 5.5",
        description: "Fastest for quick answers",
        efforts: [],
        default_effort: null,
        options: [],
        is_default: false,
      },
    ],
  },
  {
    provider: "codex",
    name: "Codex",
    models: [
      {
        id: "gpt-6.1-sol",
        name: "6.1 Sol",
        description: "OpenAI's frontier coding model",
        efforts: ["low", "medium", "high", "xhigh"],
        default_effort: "medium",
        options: [],
        is_default: true,
      },
    ],
  },
];

/** Shown once a key is added for the service (and from the start for OpenRouter). */
const API_CATALOGS: Record<string, ProviderCatalog> = {
  openrouter: {
    provider: "openrouter",
    name: "OpenRouter",
    models: [
      {
        id: "anthropic/claude-opus-5.5",
        name: "Claude Opus 5.5",
        description: "Anthropic's most capable model, through OpenRouter",
        efforts: ["low", "medium", "high"],
        // (Efforts without a default of its own, as the engine lists some: a profile's row says "Default".)
        default_effort: null,
        options: [],
        is_default: true,
      },
      {
        id: "openai/gpt-6.1",
        name: "GPT-6.1",
        description: "OpenAI's general model, through OpenRouter",
        efforts: [],
        default_effort: null,
        options: [],
        is_default: false,
      },
      {
        id: "moonshotai/kimi-k3",
        name: "Kimi K3",
        description: "",
        efforts: [],
        default_effort: null,
        options: [],
        is_default: false,
      },
    ],
  },
  anthropic: {
    provider: "anthropic",
    name: "Anthropic",
    models: [
      {
        id: "claude-opus-5-5",
        name: "Claude Opus 5.5",
        description: "Most capable, for hard problems",
        efforts: ["low", "medium", "high"],
        default_effort: "high",
        options: [],
        is_default: true,
      },
      {
        id: "claude-sonnet-5-5",
        name: "Claude Sonnet 5.5",
        description: "Fast and capable, for everyday work",
        efforts: ["low", "medium", "high"],
        default_effort: "medium",
        options: [],
        is_default: false,
      },
    ],
  },
};

const SUBSCRIPTIONS: ProviderInfo[] = [
  { id: "claude", name: "Claude Code", several_accounts: true, guided_sign_in: true },
  { id: "codex", name: "Codex", several_accounts: true, guided_sign_in: true },
  { id: "antigravity", name: "Antigravity", several_accounts: false, guided_sign_in: true },
  { id: "cursor", name: "Cursor", several_accounts: false, untried: true },
  { id: "opencode", name: "OpenCode", several_accounts: false, untried: true },
  { id: "copilot", name: "GitHub Copilot", several_accounts: false, untried: true },
  { id: "kimi", name: "Kimi Code", several_accounts: false, untried: true },
  { id: "grok", name: "Grok", several_accounts: false, untried: true },
];

const API_PROVIDERS: ApiProviderInfo[] = [
  { id: "anthropic", name: "Anthropic", needs_base_url: false },
  { id: "openai", name: "OpenAI", needs_base_url: false },
  { id: "gemini", name: "Google Gemini", needs_base_url: false },
  { id: "xai", name: "xAI", needs_base_url: false },
  { id: "moonshot", name: "Moonshot", needs_base_url: false },
  { id: "openrouter", name: "OpenRouter", needs_base_url: false },
  { id: "compatible", name: "Another compatible service", needs_base_url: true },
];

/** A stand-in list of models for a service without a sample of its own. */
function plainCatalog(provider: string): ProviderCatalog {
  const name = API_PROVIDERS.find((entry) => entry.id === provider)?.name ?? provider;
  return {
    provider,
    name,
    models: ["large", "small"].map((size, index) => ({
      id: `${provider}-${size}`,
      name: `Sample ${size} model`,
      description: index === 0 ? "A made-up model of the pretend engine" : "",
      efforts: [],
      default_effort: null,
      options: [],
      is_default: index === 0,
    })),
  };
}

/** A program that picks the model itself offers only this. */
function defaultOnly(provider: string): ProviderCatalog {
  return {
    provider,
    name: SUBSCRIPTIONS.find((entry) => entry.id === provider)?.name ?? provider,
    models: [{ id: "default", name: "Default", description: "", efforts: [], default_effort: null, options: [], is_default: true }],
  };
}

catalog.push(API_CATALOGS.openrouter!, API_CATALOGS.anthropic!);

let accounts: Account[] = [
  {
    id: "a4",
    provider: "openrouter",
    kind: "api_key",
    label: "OpenRouter",
    identity: null,
    usage: [],
    exhausted_until: null,
    paused: false,
    created_at: minutesAgo(600),
    base_url: null,
    usage_check: true,
  },
  {
    id: "a5",
    provider: "anthropic",
    kind: "api_key",
    label: "Anthropic API",
    identity: null,
    usage: [],
    exhausted_until: null,
    paused: false,
    created_at: minutesAgo(500),
    base_url: null,
  },
  {
    id: "a1",
    provider: "claude",
    kind: "subscription",
    label: "Personal",
    identity: "sam@example.com (max)",
    usage: [
      { name: "5 hour", used_percent: 42, resets_at: inMinutes(125) },
      { name: "weekly", used_percent: 81, resets_at: inMinutes(60 * 50) },
      // One model's own weekly allowance, as Claude Code's `model_scoped` gives it.
      { name: "weekly (Fable)", used_percent: 35, resets_at: inMinutes(60 * 74) },
    ],
    exhausted_until: null,
    paused: false,
    created_at: minutesAgo(9000),
    // (Read 12 minutes ago: opening the usage card asks afresh.)
    usage_checked_at: minutesAgo(12),
    usage_check: true,
  },
  {
    id: "a2",
    provider: "claude",
    kind: "subscription",
    label: "Work",
    identity: "sam@work.example (team)",
    // Its weekly limit reset since a thread read it: shown as not known.
    usage: [
      { name: "5 hour", used_percent: 100, resets_at: inMinutes(48) },
      { name: "weekly", used_percent: 63, resets_at: minutesAgo(30) },
    ],
    exhausted_until: inMinutes(48),
    paused: false,
    created_at: minutesAgo(8000),
    // Read by a thread three hours ago (a check asks for it afresh).
    usage_checked_at: minutesAgo(180),
    usage_check: true,
  },
  {
    id: "a3",
    provider: "codex",
    kind: "subscription",
    label: "ChatGPT",
    identity: "sam@example.com (pro)",
    usage: [],
    exhausted_until: null,
    paused: false,
    created_at: minutesAgo(7000),
    // Never read yet; a check can ask for it.
    usage_check: true,
  },
];

/** `?noaccounts` in the address: no account is connected yet, and the message box says so. */
if (new URLSearchParams(location.search).has("noaccounts")) {
  accounts = [];
  catalog.length = 0;
}

let profiles: Profile[] = [
  {
    alias: "coder",
    rows: [
      { provider: "claude", model: "opus", effort: "high" },
      { provider: "codex", model: "gpt-6.1-sol", effort: "high" },
    ],
    accounts: null,
  },
];

let settings: Settings = {
  failover: false,
  notifications: true,
  keep_awake: true,
  sub_agents: true,
  agent_models: { "code-reviewer": "codex/gpt-6.1-sol" },
  disabled_skills: ["ship"],
  house_rules: true,
  disabled_mcp_servers: ["notes-search"],
  trusted_mcp_projects: [],
  start_with_computer: false,
  stay_on: false,
  voice: { words: [] },
  connect: "everything",
  local_mcp_servers: ["notes-search"],
  projects_dir: "C:\\Users\\sam\\Projects",
  trusted_setup: { "C:\\Users\\sam\\Projects\\shop-site": "npm ci" },
  guard: true,
  wait_for_reset: true,
  longest_wait: "one_day",
  written_names: true,
  claude_keeps_memory: false,
  codex_shared: true,
  provider_updates: true,
  auto_update: true,
  finish_sound: true,
  enter_steers: false,
  shortcuts: {},
  diff_layout: "inline",
  list_arrange: "latest",
  show_archived: false,
  search_archived: false,
  voice_languages: [],
  computer_use: false,
  computer_use_remote: false,
  computer_use_mode: "scoped",
  computer_excluded_apps: [],
  tool_search_api: false,
  claude_tool_search: false,
  mcp_tool_gateway: false,
};

/** The speech models of the preview: a handful from the real list, none of them downloaded, as on a new computer. */
let speechModels: SpeechModel[] = [
  {
    id: "parakeet-unified-en-0.6b",
    name: "Parakeet Unified English 0.6B",
    about: "Best all-around choice for English dictation",
    bytes: 731_357_568,
    licence: "cc-by-4.0",
    languages: ["en"],
    detects: false,
    wrong: { en: 3.99 },
    seconds: 2.15,
    downloaded: false,
    partly: 0,
  },
  {
    id: "canary-180m-flash",
    name: "Canary 180M Flash",
    about: "Tiny, fast, and runs well on any hardware",
    bytes: 218_447_648,
    licence: "cc-by-4.0",
    languages: ["en", "de", "es", "fr"],
    detects: false,
    wrong: { en: 5.98, de: 7.33, es: 6.54, fr: 8.53 },
    seconds: 1.38,
    downloaded: false,
    partly: 0,
  },
  {
    id: "parakeet-ultra",
    name: "Parakeet Ultra",
    about: "Best accuracy across 25 European languages",
    bytes: 740_363_168,
    licence: "cc-by-4.0",
    languages: ["en", "de", "fr", "es", "it", "pt", "ru", "uk", "hr", "sl", "lv", "lt", "et", "fi", "sv", "da", "nl", "pl", "cs", "sk", "hu", "ro", "bg", "el", "mt"],
    detects: true,
    wrong: { en: 4.26, de: 4.58, fr: 4.66, es: 3.06, it: 2.34, pt: 4.16, ru: 5.63, uk: 5.71, hr: 11.3, sl: 18.98, lv: 18.04, lt: 17.06, et: 14.44, fi: 11.14, sv: 12.83, da: 15.98, nl: 6.7, pl: 6.16, cs: 11.04, sk: 7.83, hu: 13.09, ro: 10.12, bg: 11.04, el: 32.25, mt: 17.01 },
    seconds: 2.26,
    downloaded: false,
    partly: 0,
  },
  {
    id: "parakeet-tdt-0.6b-v3",
    name: "Parakeet TDT 0.6B v3",
    about: "Fast and accurate, great overall multilingual pick",
    bytes: 739_508_576,
    licence: "cc-by-4.0",
    languages: ["bg", "hr", "cs", "da", "nl", "en", "et", "fi", "fr", "de", "el", "hu", "it", "lv", "lt", "mt", "pl", "pt", "ro", "ru", "sk", "sl", "es", "sv", "uk"],
    detects: true,
    wrong: { bg: 12.81, hr: 12.59, cs: 12.31, da: 18.64, nl: 7.66, en: 4.83, et: 17.96, fi: 13.3, fr: 5.3, de: 5.24, el: 35.33, hu: 16.06, it: 3.02, lv: 23.77, lt: 22.2, mt: 20.63, pl: 7.37, pt: 4.96, ro: 12.62, ru: 6.54, sk: 10.19, sl: 24.3, es: 3.65, sv: 15.25, uk: 6.84 },
    seconds: 2.2,
    downloaded: false,
    partly: 0,
  },
  {
    id: "canary-1b-v2",
    name: "Canary 1B v2",
    about: "Most accurate small model for European languages",
    bytes: 1_144_290_016,
    licence: "cc-by-4.0",
    languages: ["bg", "hr", "cs", "da", "nl", "en", "et", "fi", "fr", "de", "el", "hu", "it", "lv", "lt", "mt", "pl", "pt", "ro", "sk", "sl", "es", "sv", "ru", "uk"],
    detects: false,
    wrong: { bg: 9.22, hr: 8.4, cs: 8.56, da: 11.34, nl: 6.28, en: 4.47, et: 12.72, fi: 8.86, fr: 5.09, de: 4.46, el: 26.02, hu: 13.06, it: 3.1, lv: 10.41, lt: 13.45, mt: 19.75, pl: 6.88, pt: 4.5, ro: 6.87, sk: 6.84, sl: 12.76, es: 3.1, sv: 9.74, ru: 7.83, uk: 10.58 },
    seconds: 3.6,
    downloaded: false,
    partly: 0,
  },
  {
    id: "parakeet-tdt_ctc-110m",
    name: "Parakeet TDT-CTC 110M",
    about: "Tiny English model, virtually instant even on CPU",
    bytes: 135_373_280,
    licence: "cc-by-4.0",
    languages: ["en"],
    detects: false,
    wrong: { en: 6.11 },
    seconds: 0.6,
    downloaded: false,
    partly: 0,
  },
  {
    id: "canary-qwen-2.5b",
    name: "Canary-Qwen 2.5B",
    about: "Very accurate English. Slow without a GPU.",
    bytes: 2_797_548_928,
    licence: "cc-by-4.0",
    languages: ["en"],
    detects: false,
    wrong: { en: 3.58 },
    seconds: 11.95,
    downloaded: false,
    partly: 0,
  },
  {
    id: "moonshine-tiny",
    name: "Moonshine Tiny",
    about: "Moonshine Tiny speech-to-text.",
    bytes: 35_466_912,
    licence: "mit",
    languages: ["en"],
    detects: false,
    wrong: { en: 14.13 },
    seconds: 0.73,
    downloaded: false,
    partly: 0,
  },
];

function thread(
  id: string,
  title: string,
  project: string,
  status: ThreadSnapshot["meta"]["status"],
  age: number,
  more: Partial<ThreadSnapshot["meta"]> = {},
): ThreadSnapshot {
  return {
    meta: {
      id,
      title,
      project_dir: project,
      target: { provider: "claude", model: "opus", effort: "high" },
      account: "a1",
      permission: "ask",
      status,
      archived: false,
      parent: null,
      profile: null,
      agent: null,
      read_only: false,
      isolation: "folder",
      workspace: null,
      pinned: false,
      created_at: minutesAgo(age),
      updated_at: minutesAgo(Math.max(0, age - 3)),
      ...more,
    },
    queue: [],
    usage: { input_tokens: 48_200, output_tokens: 3_900, context_used: 61_000, context_window: 200_000 },
  };
}

const SHOP = "C:\\Users\\sam\\Projects\\shop-site";
const API = "C:\\Users\\sam\\Projects\\billing-api";
/** A folder that is not a git repository: nothing can be reviewed there. */
const NOTES = "C:\\Users\\sam\\Documents\\meeting-notes";
const COPIES = "C:\\Users\\sam\\.octet\\worktrees";
/** Where a thread without a project gets an empty folder of its own (`<octet home>/chats/<thread id>`). */
const CHATS = "C:\\Users\\sam\\.octet\\chats";

/** What a new thread is made with for `project_dir`: an empty one means just a conversation (capability `no_project`). */
function startedIn(id: string, project: string, chats: string, separator: string): Partial<ThreadSnapshot["meta"]> & { project_dir: string } {
  return project === "" ? { project_dir: `${chats}${separator}${id}`, isolation: "folder", no_project: true } : { project_dir: project };
}

function copyOf(id: string, project: string, branch: string): NonNullable<ThreadSnapshot["meta"]["workspace"]> {
  return { path: `${COPIES}\\${id}`, root: `${COPIES}\\${id}`, branch, base: "4c1d9e7", repo: project };
}

const threads = new Map<string, ThreadSnapshot>(
  [
    thread("t1", "Fix the checkout total rounding", SHOP, "waiting_approval", 14),
    thread("t2", "Review of the rounding fix", SHOP, "idle", 9, {
      parent: "t1",
      agent: "code-reviewer",
      read_only: true,
      target: { provider: "codex", model: "gpt-6.1-sol", effort: "medium" },
      account: "a3",
    }),
    thread("t3", "Add a dark theme to the product page", SHOP, "running", 55, { profile: "coder" }),
    thread("t9", "Check the sign-up page in the browser", SHOP, "waiting_approval", 6),
    thread("t4", "Why are invoices sent twice?", API, "idle", 60 * 26, {
      isolation: "copy",
      workspace: copyOf("t4", API, "octet/why-are-invoices-sent-twice-7be21f04"),
    }),
    thread("t5", "Upgrade to the new payments library", API, "error", 60 * 49),
    // The billing API's threads with copies of their own, as merging them
    // together goes (`project_merge`; see MERGE_START).
    thread("t11", "Retry failed webhooks", API, "idle", 60 * 3, {
      isolation: "copy",
      workspace: copyOf("t11", API, "octet/retry-failed-webhooks-1c0a7e52"),
    }),
    thread("t12", "Add a PDF of each invoice", API, "idle", 60 * 5, {
      isolation: "copy",
      workspace: copyOf("t12", API, "octet/add-a-pdf-of-each-invoice-58d2b913"),
    }),
    thread("t13", "Rename the customer fields", API, "idle", 60 * 8, {
      isolation: "copy",
      workspace: copyOf("t13", API, "octet/rename-the-customer-fields-9e41f0c7"),
    }),
    thread("t14", "Move the tax rules to their own file", API, "idle", 60 * 12, {
      isolation: "copy",
      workspace: copyOf("t14", API, "octet/move-the-tax-rules-to-their-own-file-27b6d3a1"),
    }),
    thread("t15", "Log every refund", API, "running", 20, {
      isolation: "copy",
      workspace: copyOf("t15", API, "octet/log-every-refund-e83c5f60"),
    }),
    thread("t6", "Tidy up the meeting notes", NOTES, "idle", 60 * 30, { unread: true }),
    // The AI asks questions with choices (`questions`; see QUESTIONS_START): two requests wait.
    thread("t16", "Plan the room booking app", SHOP, "waiting_approval", 3, { asks_question: true }),
    thread("t8", runTitle("Morning summary", new Date(Date.now() - 95 * 60_000)), SHOP, "idle", 95, {
      automation: "au1",
      unread: true,
    }),
    // Just a conversation: no project folder, an empty one of its own (and Antigravity, which says how it runs here).
    thread("t10", "Ideas for the team offsite", `${CHATS}\\t10`, "idle", 60 * 5, {
      no_project: true,
      target: { provider: "antigravity", model: "default", effort: null },
      account: null,
    }),
  ].map((entry) => [entry.meta.id, entry]),
);

/**
 * The branch each sample thread works on and its pull request, as an engine
 * with `pull_requests` tells them: one in each state. (Pretend: on a real
 * computer the threads of one folder share its branch.) A thread not in here
 * has no branch (no git, or no project folder).
 */
const pr = (number: number, project: string, title: string, state: PullRequestState): PullRequestInfo => ({
  number,
  url: `https://github.com/sam/${project}/pull/${number}`,
  title,
  state,
});
const GIT: Record<string, Omit<ThreadGit, "thread">> = {
  t1: { branch: "fix/checkout-rounding", pull_request: pr(142, "shop-site", "Round the checkout total to whole cents", "open") },
  // A sub-agent works in the folder of the thread that started it.
  t2: { branch: "fix/checkout-rounding", pull_request: pr(142, "shop-site", "Round the checkout total to whole cents", "open") },
  t3: {
    branch: "feature/dark-theme-for-the-product-page-and-its-reviews",
    pull_request: pr(139, "shop-site", "Dark theme for the product page", "draft"),
  },
  t4: {
    branch: "octet/why-are-invoices-sent-twice-7be21f04",
    pull_request: pr(57, "billing-api", "Send each invoice once, even when the payment is retried", "merged"),
  },
  t5: { branch: "upgrade/payments-library-5", pull_request: pr(51, "billing-api", "Upgrade to version 5 of the payments library", "closed") },
  t8: { branch: "main", pull_request: null },
  t9: { branch: "main", pull_request: null },
};
/** What an engine with `pull_requests` says of one of its threads. */
const gitOf = (id: string): ThreadGit => ({ thread: id, branch: null, pull_request: null, ...GIT[id] });
const SERVER_GIT: Record<string, Omit<ThreadGit, "thread">> = {
  s1: { branch: "deps/nightly", pull_request: pr(311, "billing-api", "Nightly dependency updates", "open") },
  s2: { branch: "main", pull_request: null },
};
// ───────────────────────── files that go with messages ─────────────────────────

/** A small drawn picture as a `data:` address, standing in for a real screenshot. */
function samplePicture(label: string, colour: string): string {
  const svg =
    `<svg xmlns="http://www.w3.org/2000/svg" width="640" height="400" viewBox="0 0 640 400">` +
    `<rect width="640" height="400" fill="#f4f4f2"/><rect x="40" y="40" width="560" height="56" rx="8" fill="${colour}"/>` +
    `<rect x="40" y="128" width="360" height="24" rx="6" fill="#cdcdc8"/><rect x="40" y="172" width="460" height="24" rx="6" fill="#cdcdc8"/>` +
    `<rect x="40" y="216" width="300" height="24" rx="6" fill="#cdcdc8"/>` +
    `<text x="60" y="78" font-family="Segoe UI, sans-serif" font-size="26" fill="#ffffff">${label}</text>` +
    `<text x="40" y="330" font-family="Segoe UI, sans-serif" font-size="44" fill="#1c1f22">Total: 64.18</text></svg>`;
  return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
}

const SCREENSHOT = "C:\\Users\\sam\\Pictures\\checkout-total.png";
const ORDERS = "C:\\Users\\sam\\Downloads\\orders-march.csv";
/** A picture that was deleted since it was sent: only its name can be shown. */
const DELETED = "C:\\Users\\sam\\Pictures\\old-receipt.jpg";
const MOCKUP = "C:\\Users\\sam\\Pictures\\dark-theme-mockup.png";
const SAVED = "C:\\Users\\sam\\.octet\\attachments\\2026-11";

/** The pictures the pretend program can read, by path. */
const pictures = new Map<string, string>([
  [SCREENSHOT, samplePicture("Checkout", "#0d9488")],
  [MOCKUP, samplePicture("Product page, dark", "#1c1f22")],
]);

const attachmentOf = (path: string): Attachment => ({ path, name: fileName(path), kind: attachmentKind(path) });

/** The engine's checks on what is attached to a message. */
function attachmentsFor(paths: readonly string[] | undefined): Attachment[] {
  const list = paths ?? [];
  if (list.length > MAX_ATTACHMENTS) throw new Error(TOO_MANY);
  const missing = list.find((path) => /missing/i.test(path));
  if (missing !== undefined) throw new Error(`The file ${missing} does not exist, so the message was not sent.`);
  return list.map(attachmentOf);
}

threads.get("t3")!.queue = [
  { id: 1, text: "Also make sure the buttons keep enough contrast" },
  { id: 2, text: "Make it look like this mock-up", attachments: [attachmentOf(MOCKUP), attachmentOf(ORDERS)] },
];
// A long conversation: the AI's memory is filling up.
threads.get("t4")!.usage = { input_tokens: 139_000, output_tokens: 12_400, context_used: 151_000, context_window: 200_000 };

const events = new Map<string, OctetEvent[]>();

function log(threadId: string, ...kinds: EventKind[]): OctetEvent[] {
  const list = events.get(threadId) ?? [];
  const added = kinds.map((kind, index) => ({ seq: list.length + index, ts: new Date().toISOString(), kind }));
  events.set(threadId, [...list, ...added]);
  return added;
}

/** What still counts of a thread's log: everything a later `rewound` did not undo (`live` in event.rs). */
function live(all: readonly OctetEvent[]): OctetEvent[] {
  const kept: OctetEvent[] = [];
  for (const event of all) {
    if (event.kind.type !== "rewound") {
      kept.push(event);
      continue;
    }
    const to = event.kind.to_seq;
    const first = kept.findIndex((earlier) => typeof earlier.seq === "number" && earlier.seq >= to);
    if (first !== -1) kept.length = first;
  }
  return kept;
}

/** The messages a thread can go back to, newest first. */
function pointsOf(threadId: string): RewindPoint[] {
  const kept = live(events.get(threadId) ?? []);
  const recorded = new Set(kept.flatMap((event) => (event.kind.type === "checkpoint" ? [event.kind.message_seq] : [])));
  return kept
    .flatMap((event): RewindPoint[] =>
      event.kind.type === "user_message" && event.kind.steer !== true && typeof event.seq === "number"
        ? [{ seq: event.seq, text: event.kind.text, ts: event.ts, files: recorded.has(event.seq) }]
        : [],
    )
    .reverse();
}

// The files are recorded before a message in a git project; older messages
// (from before Octet did that) and folders that are not in git have none.
log(
  "t1",
  {
    type: "user_message",
    text: "The checkout total is sometimes off by a cent. Find out why and fix it.",
    attachments: [attachmentOf(SCREENSHOT), attachmentOf(DELETED), attachmentOf(ORDERS)],
  },
  { type: "checkpoint", commit: "9a1c3f0", message_seq: 0 },
  { type: "turn_started", target: { provider: "claude", model: "opus", effort: "high" }, account: "a1" },
  { type: "reasoning", text: "Off-by-a-cent totals usually mean floating point sums or rounding per line.\nI should look at how the cart adds things up." },
  { type: "tool_call", id: "c1", name: "Grep", input: { pattern: "toFixed|Math.round", path: "src/cart" } },
  { type: "tool_result", id: "c1", output: "src/cart/total.ts:14:  return Math.round(sum * 100) / 100;\nsrc/cart/line.ts:8:   const price = +(unit * quantity).toFixed(2);" },
  { type: "tool_call", id: "c2", name: "Read", input: { file_path: "src/cart/total.ts" } },
  { type: "tool_result", id: "c2", output: "export function total(lines: Line[]) {\n  let sum = 0;\n  for (const line of lines) sum += line.price * (1 + line.taxRate);\n  return Math.round(sum * 100) / 100;\n}" },
  {
    type: "assistant_message",
    text: "I found it. The total adds up **prices with tax as decimals** and rounds once at the end, while each line shown to the customer is rounded on its own. With three items at 19.99 and 7% tax:\n\n| | Per line | At the end |\n|---|---|---|\n| Sum | 64.17 | 64.1679 → 64.17 |\n| With a 0.333 discount | 63.83 | 63.84 |\n\nThe fix is to do the arithmetic in whole cents:\n\n```ts\nexport function total(lines: Line[]): number {\n  const cents = lines.reduce((sum, line) => sum + lineCents(line), 0);\n  return cents / 100;\n}\n```\n\nI'll make that change and add a test for the three-item case.",
  },
  { type: "tool_call", id: "c3", name: "Edit", input: { file_path: "src/cart/total.ts" } },
  { type: "tool_result", id: "c3", output: "" },
  { type: "approval_request", id: "p1", tool: "Bash", summary: "npm test -- cart" },
);
// The two standing facts Antigravity tells about how it runs here: notes, shown under "About this thread".
log(
  "t10",
  { type: "user_message", text: "Give me five ideas for the team offsite in March. We are twelve people." },
  { type: "turn_started", target: { provider: "antigravity", model: "default", effort: null }, account: null },
  {
    type: "note",
    text:
      "Antigravity is running in its older, simpler way here, so it cannot ask for your OK or take a message while it works. " +
      "This version of Antigravity is too old for the newer way; updating Antigravity fixes it.",
  },
  {
    type: "note",
    text:
      "Antigravity cannot ask for your OK through Octet. In this permission mode it skips anything that would need one. " +
      "Choose the permission mode accept-edits or full-auto to let it change files.",
  },
  {
    type: "assistant_message",
    text: "Five ideas for twelve people in March:\n\n1. A cooking class, with lunch as the result\n2. A day of hiking with a guide, and a cabin for the evening\n3. A workshop on a question the team has put off\n4. An escape room, then dinner\n5. A city walk with a local historian",
  },
  { type: "turn_completed", stop: "completed" },
);
log(
  "t2",
  { type: "user_message", text: "Review the change to src/cart/total.ts for bugs and edge cases." },
  { type: "turn_started", target: { provider: "codex", model: "gpt-6.1-sol", effort: "medium" }, account: "a3" },
  { type: "assistant_message", text: "The change is correct. One thing to check: `lineCents` rounds half up, but refunds are negative, and `Math.round(-0.5)` is `-0`. Use a helper that rounds away from zero." },
  { type: "turn_completed", stop: "completed" },
);
// The browser's tools, as the AI uses them: folded lines, and the questions they ask in "Ask every time".
log(
  "t9",
  { type: "user_message", text: "Start the shop and check that signing up works. Compare the prices with example.com." },
  { type: "turn_started", target: { provider: "claude", model: "opus", effort: "high" }, account: "a1" },
  { type: "tool_call", id: "b1", name: "Bash", input: { command: "npm run dev" } },
  { type: "tool_result", id: "b1", output: "  VITE v8.3.8  ready in 412 ms\n  ➜  Local:   http://localhost:3000/" },
  { type: "tool_call", id: "b2", name: "mcp__octet__browser_open", input: { address: "http://localhost:3000/signup" } },
  { type: "tool_result", id: "b2", output: "Opened http://localhost:3000/signup in t1 (Shop — Sign up)." },
  { type: "tool_call", id: "b3", name: "mcp__octet__browser_snapshot", input: {} },
  { type: "tool_result", id: "b3", output: 'heading "Create your account" [e1]\ntextbox "Email" [e2]\nbutton "Sign up" [e3]' },
  { type: "tool_call", id: "b4", name: "mcp__octet__browser_act", input: { action: "click", ref: "e3" } },
  { type: "tool_result", id: "b4", output: "Clicked button \"Sign up\". The page shows: Please enter an email address." },
  {
    type: "assistant_message",
    text: "The sign-up form works on this computer's page. Now I'll look at the prices on example.com, and read the total the page works out.",
  },
  {
    type: "approval_request",
    id: "q1",
    tool: "mcp__octet__browser_open",
    summary: "Open example.com in the browser",
    detail: "https://example.com/pricing",
  },
  {
    type: "approval_request",
    id: "q3",
    tool: "browser_snapshot",
    summary: "Read the page at docs.example.org",
    detail: "https://docs.example.org/payments/checkout",
  },
  {
    type: "approval_request",
    id: "q2",
    tool: "mcp__octet__browser_evaluate",
    summary: "Run script in the page at localhost:3000",
    detail:
      "const rows = [...document.querySelectorAll('.cart-row')];\nconst total = rows\n  .map((row) => Number(row.dataset.cents))\n  .reduce((sum, cents) => sum + cents, 0);\nreturn { rows: rows.length, total: total / 100, shown: document.querySelector('#total')?.textContent };",
  },
);
log(
  "t3",
  { type: "user_message", text: "Add a dark theme to the product page." },
  { type: "turn_started", target: { provider: "claude", model: "opus", effort: "high" }, account: "a2" },
  { type: "tool_call", id: "d1", name: "Read", input: { file_path: "src/pages/product.css" } },
  { type: "tool_result", id: "d1", output: "…" },
  { type: "info", text: "The account “Work” ran out of usage. Carrying on with “Personal”." },
  { type: "turn_started", target: { provider: "claude", model: "opus", effort: "high" }, account: "a1" },
  { type: "tool_call", id: "d2", name: "Bash", input: { command: "npm run build" } },
);
log(
  "t4",
  { type: "user_message", text: "Why are invoices sent twice?" },
  { type: "turn_started", target: { provider: "claude", model: "opus", effort: "high" }, account: "a1" },
  { type: "assistant_message", text: "The retry in `sendInvoice` runs again when the mail server answers slowly, even though the first attempt went through. See [the retry docs](https://example.com/retries)." },
  { type: "turn_completed", stop: "completed" },
  { type: "user_message", text: "Fix it so that a slow answer does not send the mail a second time.\nKeep the change small." },
  { type: "checkpoint", commit: "51c0a3e", message_seq: 4 },
  { type: "turn_started", target: { provider: "claude", model: "opus", effort: "high" }, account: "a1" },
  { type: "tool_call", id: "e1", name: "Edit", input: { file_path: "src/mail/sendInvoice.ts" } },
  { type: "tool_result", id: "e1", output: "" },
  { type: "assistant_message", text: "Every attempt now carries the same key, so the mail server can tell a second attempt from a second invoice. I also stopped retrying on anything but a timeout." },
  { type: "turn_completed", stop: "completed" },
  { type: "user_message", text: "Update the docs to match." },
  { type: "checkpoint", commit: "e7f4b92", message_seq: 11 },
  { type: "turn_started", target: { provider: "claude", model: "opus", effort: "high" }, account: "a1" },
  { type: "assistant_message", text: "Done: `docs/sending-invoices.md` now describes the two attempts and the key." },
  { type: "turn_completed", stop: "completed" },
);
// (A log is written at one moment here; t4's events are spread out, so that the page can say how long its work took.)
spreadOut("t4", 33.5);

function spreadOut(threadId: string, seconds: number): void {
  const list = events.get(threadId) ?? [];
  const end = Date.now();
  events.set(
    threadId,
    list.map((event, index) => ({ ...event, ts: new Date(end - (list.length - 1 - index) * seconds * 1000).toISOString() })),
  );
}
// ───────────────────────── the AI's questions with choices (capability `questions`) ─────────────────────────
//
// QUESTIONS_START. "Plan the room booking app" waits for two requests of the
// AI's questions: one question with three options, then three questions (one
// where several may be chosen, one answered by typing, one that takes only
// its options). "Tidy up the meeting notes" has one that was answered. An
// engine without `questions` (`?old`, octetMock.without("questions")) never
// lists that thread nor sends these events. In the console:
//
//   octetMock.questionAsks("t15")      the AI of a thread asks a question with choices
//   octetMock.answeredElsewhere("t16") the open question was answered on another device just now
//                                      (this window has not heard yet: its answer is refused)
//   octetMock.programGoes("t16")       the thread's AI program goes: what it asked closes without an answer
//   octetMock.questionMarks(false)     the engine is from before `asks_question` in the threads' meta
//
// The threads' meta say `asks_question: true` while a question is open (the
// list's "Input" mark for a thread no window has opened). A turn that ends,
// is stopped or fails closes its open questions first (`question_resolved`,
// `dismissed: true`), as the engine itself does.

/** The capability of the AI's questions with choices. */
const QUESTIONS = "questions";
/** The engine's sentence for an answer to a question that is no longer open (or never was). */
export const QUESTION_NOT_OPEN = "This thread has no open question with that id. It may have been answered already.";
/** The threads that are only there for an engine with `questions`. */
const ASKING_THREADS = new Set(["t16"]);
/** One question with three options. */
export const MOCK_QUESTION_ONE: EventKind = {
  type: "question_request",
  id: "q-database",
  questions: [
    {
      id: "q1",
      header: "Database",
      question: "Which database should the app use?",
      options: [
        { label: "SQLite", description: "One file, nothing to run." },
        {
          label: "Postgres",
          description: "A server of its own.",
          preview: "Runs beside the app:\n\n```sh\ndocker run -p 5432:5432 postgres:17\n```",
        },
        { label: "MySQL", description: "What the hosting company offers." },
      ],
      multiple: false,
      other: true,
    },
  ],
};
/** Three questions: several may be chosen in the first, the second is typed, the third takes only its options. */
export const MOCK_QUESTION_THREE: EventKind = {
  type: "question_request",
  id: "q-first-version",
  questions: [
    {
      id: "q1",
      header: "Features",
      question: "Which features should the **first version** have?",
      options: [
        { label: "Calendar view", description: "The week's bookings at a glance." },
        { label: "Email reminders", description: "A note the day before." },
        { label: "Recurring bookings", description: "The same room every Monday." },
      ],
      multiple: true,
      other: true,
    },
    { id: "q2", header: "Name", question: "What should the app be called?", options: [], multiple: false, other: true },
    {
      id: "q3",
      header: "Sign-in",
      question: "How do people sign in?",
      options: [
        { label: "Company accounts", description: "The accounts people already have at work." },
        { label: "Email and password", description: "An account made for this app." },
      ],
      multiple: false,
      other: false,
    },
  ],
};
log(
  "t16",
  { type: "user_message", text: "Start a small app for booking the meeting rooms." },
  { type: "turn_started", target: { provider: "claude", model: "opus", effort: "high" }, account: "a1" },
  { type: "assistant_message", text: "Before I start, I need a few choices from you." },
  MOCK_QUESTION_ONE,
  MOCK_QUESTION_THREE,
);
log(
  "t6",
  { type: "user_message", text: "Put the notes from March into one file per meeting." },
  { type: "turn_started", target: { provider: "claude", model: "opus", effort: "high" }, account: "a1" },
  {
    type: "question_request",
    id: "q-notes-format",
    questions: [
      {
        id: "q1",
        header: "Format",
        question: "Which format should the files be in?",
        options: [
          { label: "Markdown", description: "Plain text with headings." },
          { label: "Word", description: "A .docx for each meeting." },
        ],
        multiple: false,
        other: true,
      },
      { id: "q2", header: "", question: "How should the files be named?", options: [], multiple: false, other: true },
    ],
  },
  {
    type: "question_resolved",
    id: "q-notes-format",
    answers: [
      { id: "q1", labels: ["Markdown"], text: "" },
      { id: "q2", labels: [], text: "By date, like 2026-03-14 Team sync" },
    ],
    dismissed: false,
  },
  { type: "assistant_message", text: "Done: there are now six files, one per meeting, named by date." },
  { type: "turn_completed", stop: "completed" },
);
log(
  "t5",
  { type: "user_message", text: "Upgrade to the new payments library." },
  { type: "turn_started", target: { provider: "claude", model: "opus", effort: "high" }, account: "a1" },
  { type: "error", message: "The sign-in for “Personal” has expired.", kind: "auth" },
  { type: "turn_completed", stop: "failed" },
);

// ───────────────────────── finding and saving threads ─────────────────────────

/** Threads taken out of the list. They can still be found (when asked), opened and saved. */
const archived = new Map<string, ThreadSnapshot>([
  ["t7", thread("t7", "Try a faster rounding for the cart", SHOP, "idle", 60 * 24 * 9, { archived: true })],
]);
log(
  "t7",
  { type: "user_message", text: "Would rounding the cart total with integer maths be faster than what we have?" },
  { type: "turn_started", target: { provider: "claude", model: "opus", effort: "high" }, account: "a1" },
  { type: "assistant_message", text: "Barely: the rounding is not what makes the cart slow. I would leave it as it is." },
  { type: "turn_completed", stop: "completed" },
);

const anyThread = (id: string): ThreadSnapshot | undefined => threads.get(id) ?? archived.get(id);

/** Deleting a thread for good (`thread_delete`, `thread_delete_look`, `thread_deleted`). */
const THREAD_DELETE = "thread_delete";
/** The projects the engine keeps (`project_list`, `project_set`, `project_remove`, `projects`). */
const PROJECT_PAGES = "project_pages";
/** A project removed with its folder and files (`project_remove`'s `files`, `files_removable`). */
const PROJECT_FILES = "project_files";
/** A folder as the engine compares it: no separator at the end, and on Windows without regard to case or to `/` and `\`. */
const projectKey = (dir: string) => dir.replace(/\//g, "\\").replace(/\\+$/, "").toLowerCase();
const PROJECT_BEING_REMOVED = "This project is being removed.";
/** Merging a project's threads together (`project_work`, `thread_update`, `thread_update_undo`, `project_merge_all`, `project_push`). */
const PROJECT_MERGE = "project_merge";
/**
 * GitHub accounts, a project's repository and account, and bringing in what
 * GitHub got (`github_accounts`, `github_logins`, `github_account_add`,
 * `github_account_remove`, `github_repositories`, `project_repository_set`,
 * `project_repository_create`, `project_pull`).
 */
const GITHUB = "github_accounts";
const GITHUB_NO_SUCH = "There is no such GitHub account.";
const GITHUB_NOT_GIT = "This folder is not a git repository yet.";
const GITHUB_NEEDS_ACCOUNT = "Choose a GitHub account to clone owner/name with, or give the repository's whole address.";
/**
 * The accounts as each stand-in starts: "Work" by its token (usable), and
 * "Personal", a login of gh that gh no longer has (not usable). gh has one
 * login of its own, which is no account yet.
 */
const GITHUB_ACCOUNTS_START: GithubAccount[] = [
  { id: "gh-work", label: "Work", host: "github.com", login: "sam-at-acme", kind: "token", usable: true },
  { id: "gh-personal", label: "Personal", host: "github.com", login: "sam-old", kind: "gh", usable: false },
];
const GITHUB_LOGINS: GithubLogin[] = [{ host: "github.com", login: "sam-builds", active: true }];
/** What the accounts can reach on GitHub, newest pushed first. */
const GITHUB_REPOS: GithubRepo[] = [
  { owner: "acme", name: "billing-api", private: true, description: "Invoices, refunds and the tax rules", pushed_at: "2026-12-02T16:20:00Z", default_branch: "main" },
  { owner: "sam-at-acme", name: "notes-search", private: false, description: "A tool server for meeting notes", pushed_at: "2026-11-20T09:00:00Z", default_branch: "main" },
  { owner: "acme", name: "shop-site", private: true, description: null, pushed_at: "2026-10-01T12:00:00Z", default_branch: "main" },
];
/**
 * How each thread with a copy stands against its project's branch (a thread
 * not in here: nothing to merge), as each stand-in starts. In the billing API: "Why are invoices sent
 * twice?" is ready to merge, "Retry failed webhooks" has work not committed,
 * "Add a PDF of each invoice" is behind, "Rename the customer fields" would
 * clash in two files, "Move the tax rules…" has a combining open, and "Log
 * every refund" is working.
 */
const MERGE_START: Record<string, { ahead: number; behind: number; uncommitted: boolean; clashes: string[]; combining: string[] | null }> = {
  t4: { ahead: 3, behind: 0, uncommitted: false, clashes: [], combining: null },
  t11: { ahead: 1, behind: 0, uncommitted: true, clashes: [], combining: null },
  t12: { ahead: 2, behind: 4, uncommitted: false, clashes: [], combining: null },
  t13: { ahead: 2, behind: 4, uncommitted: false, clashes: ["src/customers/model.ts", "src/invoices/render.ts"], combining: null },
  t14: { ahead: 1, behind: 4, uncommitted: true, clashes: ["src/tax/rules.ts"], combining: ["src/tax/rules.ts"] },
  t15: { ahead: 1, behind: 0, uncommitted: true, clashes: [], combining: null },
};
/** Each project folder in git: its branch, what is not committed there, and what it has to push (`to_push` null: it follows no remote branch). */
const BRANCHES_START: Record<string, { branch: string | null; uncommitted: number; to_push: number | null; remote: string | null }> = {
  [projectKey(API)]: { branch: "main", uncommitted: 0, to_push: 2, remote: "origin" },
  [projectKey(SHOP)]: { branch: "main", uncommitted: 0, to_push: 0, remote: "origin" },
};
/**
 * A project's repository on GitHub and its account (`github_accounts`), as
 * each stand-in starts: the billing API is acme/billing-api, as "Work", and
 * GitHub has one commit it has not; the shop's origin is the company's own
 * server, not GitHub, so it has neither.
 */
const GITHUB_PROJECTS_START: Record<string, { repository: GithubRepository; remote: string; github_account: string | null }> = {
  [projectKey(API)]: { repository: { host: "github.com", owner: "acme", name: "billing-api" }, remote: "origin", github_account: "gh-work" },
};
const TO_PULL_START: Record<string, number> = { [projectKey(API)]: 1 };
/**
 * A project's servers (`servers`, `server_add`, `server_set`, `server_remove`,
 * `server_lock`, `server_unlock`, `server_forget_host`), as an engine on
 * Windows answers them: the billing API has three, as each stand-in starts.
 * "staging" has a key without a passphrase and is pinned; "db-replica" has a
 * locked key that is not open (its pretend passphrase is
 * `MOCK_SERVER_PASSPHRASE`), asked once per thread; "old-box" answered with a
 * different identity than the one it was pinned to.
 */
const SERVERS_OF_PROJECTS = "project_servers";
export const MOCK_SERVER_PASSPHRASE = "correct horse battery";
const SERVER_NO_SUCH = "There is no such server.";
const SERVER_WRONG = "That passphrase does not open this key.";
const SERVER_WAIT = "Five wrong passphrases in a row: try again in a minute.";
const SERVER_MADE_LOCKED =
  "A locked key is made where its passphrase is typed: with `octet server add` in a terminal, or in the window.";
const pretendKey = (name: string, fingerprint: string) => ({
  algorithm: "ssh-ed25519",
  public: `ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI${fingerprint.slice(7, 30)}Q octet-${name}`,
  fingerprint,
});
const pretendHost = (fingerprint: string) => ({
  algorithm: "ssh-ed25519",
  fingerprint,
  key: `ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI${fingerprint.slice(7, 30)}h`,
});
const SERVERS_START: ServerInfo[] = [
  {
    id: "srv-staging",
    project: API,
    name: "staging",
    host: "203.0.113.5",
    port: 22,
    user: "deploy",
    note: "The staging box; the app lives in /srv/billing-api.",
    key: pretendKey("staging", "SHA256:4vYc0Q2rN7kq1mZxW5bH8sT3uE6pL9aD2fG0jK7nR1o"),
    locked: false,
    host_key: pretendHost("SHA256:Zt1o8VqN3cX6bL2mK9pR4sW7yA0dF5gH8jE1uI3oT6q"),
    rule: "ask",
    last_used: "2026-12-02T15:40:00Z",
    unlocked: true,
  },
  {
    id: "srv-db",
    project: API,
    name: "db-replica",
    host: "db.internal.example",
    port: 2222,
    user: "readonly",
    note: "A copy of the database; nothing here may be changed.",
    key: pretendKey("db-replica", "SHA256:p3Hk9Lm2Qx7Vb1Nc8Zr5Tw0Ys4Ue6Ia3Od9Fg2Jh5K"),
    locked: true,
    host_key: pretendHost("SHA256:Rb7Nq2Xc5Vm8Lk1Jh4Gf6Ds9Az3Pw0Oe2Iu5Yt8Tr1E"),
    rule: "thread",
    unlocked: false,
  },
  {
    id: "srv-old",
    project: API,
    name: "old-box",
    host: "198.51.100.23",
    port: 22,
    user: "root",
    note: "",
    key: pretendKey("old-box", "SHA256:Hw4Jk7Lp0Qs3Xv6Bn9Mc2Za5Re8Ty1Ui4Op7As0Df3G"),
    locked: false,
    host_key: pretendHost("SHA256:Gq2We5Rt8Yu1Io4Pa7Sd0Fg3Hj6Kl9Zx2Cv5Bn8Mm1Q"),
    host_key_changed: pretendHost("SHA256:Nb3Vc6Xz9Lk2Jh5Gf8Ds1Ap4Oi7Uy0Tr3Ew6Qq9Ww2E"),
    rule: "ask",
    last_used: "2026-11-28T09:12:00Z",
    unlocked: true,
  },
];
/**
 * The question Octet asks before the AI uses a server, as the thread's card
 * shows it (`octetMock.serverAsks`): what is run, on which server, and the
 * server's fingerprint the first time.
 */
export const MOCK_SERVER_QUESTION = {
  type: "approval_request" as const,
  id: "octet-server-mock1",
  tool: "server_run",
  summary: "Run a command on staging (deploy@203.0.113.5)",
  detail: "cd /srv/billing-api && git pull && systemctl restart billing-api",
};
/** The same question about a server Octet has not connected to yet: its fingerprint goes with it. */
export const MOCK_SERVER_FIRST_QUESTION = {
  type: "approval_request" as const,
  id: "octet-server-mock2",
  tool: "server_run",
  summary: "Run a command on worker (deploy@198.51.100.40)",
  detail: "df -h / && uptime\n\nFirst time: its fingerprint is SHA256:Qm4Lr8Tz1Xc6Vb3Nk9Hd2Sf5Wg0Ja7Pe4Yu1Io8Rt3E",
};
/** What `server_run` gave back for the question above, as the AI's program is handed it. */
const MOCK_SERVER_RAN = JSON.stringify({
  exit_code: 0,
  stdout: "Already up to date.\n● billing-api.service - Billing API\n     Active: active (running) since Thu 2026-12-03 10:02:11 UTC",
  stderr: "",
  cut: false,
  timed_out: false,
});
/** The pretend program's words where it reads the person's own key file. */
const KEY_FILE_LOCKED = "That key file is locked: type its passphrase too.";
const NO_RSA = "Octet does not use RSA keys. Let Octet make a new key, or use an Ed25519 key.";
const NEEDS_PASSPHRASE =
  "On this computer a server's key must have a passphrase: an AI program could otherwise read it from Octet's own folder.";
/**
 * This computer's secrets (`secrets`, `secret_*`), as an engine on Windows
 * answers them: three, locked with a passphrase (the pretend one is
 * `MOCK_SECRETS_PASSPHRASE`, which says it is made up). Their values live in
 * the pretend key store only (`secretValues` in each stand-in): never in an
 * answer, a notice or the console. `octetMock.secretsOnFiles()` shows a
 * computer whose key store is files (a passphrase required, none set yet);
 * `?phone` shows them from another device.
 */
const SECRETS_KEPT = "secrets";
export const MOCK_SECRETS_PASSPHRASE = "not-a-real-passphrase";
const SECRETS_START: SecretInfo[] = [
  { name: "api-token", note: "The staging API's token, sent as a bearer token.", rule: "ask", changed: "2026-11-30T09:15:00Z" },
  { name: "db-password", note: "The billing database, user billing.", rule: "thread", changed: "2026-11-21T16:40:00Z" },
  { name: "deploy-key", note: "The SSH key the deploy script reads from DEPLOY_KEY.", rule: "ask", changed: "2026-12-02T11:05:00Z" },
];
/**
 * Server's secrets (an engine on Linux: its key store is files, so they keep
 * a passphrase, and they are locked). Seen from this window they are another
 * computer's: listed, changed, removed and locked from here; a value or the
 * passphrase only ever typed on Server itself, so there is none of them here.
 */
const SERVER_SECRETS_START: SecretInfo[] = [
  { name: "registry-token", note: "Pushes the billing API's images to the registry.", rule: "ask", changed: "2026-11-28T08:20:00Z" },
  { name: "smtp-password", note: "The mail relay, user robot.", rule: "thread", changed: "2026-11-12T19:02:00Z" },
];
/** What the pretend Server says to a value or the passphrase sent from another device (the page never sends one). */
const SERVER_SECRET_HERE_ONLY = "A secret's value and the passphrase are typed on Server itself.";
/** The pretend values: made-up strings that say so. */
const SECRET_VALUES_START: Record<string, string> = {
  "api-token": "not-a-real-secret-api-token-0001",
  "db-password": "not-a-real-secret-db-password-0002",
  "deploy-key": "-----BEGIN NOT A REAL KEY-----\nnot-a-real-secret-deploy-key-0003\n-----END NOT A REAL KEY-----",
};
const SECRET_NO_SUCH = "There is no such secret.";
const SECRET_LOCKED = "The secrets are locked. Unlock them first.";
const SECRET_WRONG = "That passphrase does not open the secrets.";
const SECRET_WAIT = "Five wrong passphrases in a row: try again in a minute.";
const SECRET_NEEDS_LOCK =
  "On this computer secrets need a passphrase first: an AI program could otherwise read them from Octet's own folder.";
const SECRET_KEEPS_LOCK =
  "On this computer the secrets must keep their passphrase: an AI program could otherwise read them from Octet's own folder.";
const SECRET_OLD_NEEDED = "Type the passphrase the secrets have now, too.";
const SECRET_NONE_TO_REMOVE = "The secrets have no passphrase to remove.";
/** `secret_change` from asking every time to once per thread while the secrets have a passphrase (the contract's sentence). */
const SECRET_ASK_ONCE_NEEDS = "Asking only once per thread needs the secrets' passphrase, typed at the computer itself.";
/** The question Octet asks before the AI runs a command with a secret (`octetMock.secretAsks`), as the contract shapes it. */
export const MOCK_SECRET_QUESTION = {
  type: "approval_request" as const,
  id: "octet-secret-mock1",
  tool: "secret_run",
  summary: "Run a command with the secret api-token",
  detail: 'curl -s -H "Authorization: Bearer $secret(api-token)" https://staging.example.com/api/health',
};
/** What `secret_run` gave back for it: cleaned by the engine, `[secret api-token]` where the value stood. */
const MOCK_SECRET_RAN = JSON.stringify({
  exit_code: 0,
  stdout: '{"ok":true,"seen_token":"[secret api-token]"}',
  stderr: "",
  cut: false,
  timed_out: false,
});
// A thread that used this computer's secrets (`secrets`): looked at them, then ran a command with one, what it
// printed cleaned by the engine.
log(
  "t11",
  { type: "user_message", text: "Check that the staging API still answers before we retry the webhooks." },
  { type: "turn_started", target: { provider: "claude", model: "opus", effort: "high" }, account: "a1" },
  { type: "tool_call", id: "s1", name: "mcp__octet__secret_list", input: {} },
  {
    type: "tool_result",
    id: "s1",
    output: JSON.stringify({
      secrets: SECRETS_START.map((secret) => ({ name: secret.name, note: secret.note, ask: secret.rule === "ask" ? "every" : "thread" })),
      locked: false,
    }),
  },
  { type: "tool_call", id: "s2", name: "mcp__octet__secret_run", input: { command: MOCK_SECRET_QUESTION.detail } },
  { type: "tool_result", id: "s2", output: MOCK_SECRET_RAN },
  { type: "assistant_message", text: "The staging API answers: its health check says ok." },
  { type: "turn_completed", stop: "completed" },
);
/** Files in a sentence: the first five, then how many more (as the engine says them). */
const fileList = (files: readonly string[]) =>
  files.length > 5 ? `${files.slice(0, 5).join(", ")} (and ${files.length - 5} more)` : files.join(", ");
const commitCount = (count: number) => (count === 1 ? "1 commit" : `${count} commits`);
const NO_SUCH_THREAD = "Octet does not know that thread.";
/** How many files each no-project thread's own folder holds (a thread not in here: none). */
const CHAT_FILES: Record<string, number> = { t10: 4 };

// ───────────────────────── automations, and threads to look at ─────────────────────────

/** The next time a schedule comes round after `after` (`next_run` in the engine). */
function nextRun(schedule: Schedule, after: Date): string | null {
  if (schedule.kind === "every") return new Date(after.getTime() + schedule.minutes * 60_000).toISOString();
  if (schedule.kind === "once") {
    const time = Date.parse(schedule.at);
    return !Number.isNaN(time) && time > after.getTime() ? schedule.at : null;
  }
  const days = schedule.days ?? [];
  for (let ahead = 0; ahead <= 7; ahead++) {
    const at = new Date(after.getFullYear(), after.getMonth(), after.getDate() + ahead, schedule.hour, schedule.minute);
    // Monday is 1 … Sunday is 7.
    const day = ((at.getDay() + 6) % 7) + 1;
    if (at.getTime() > after.getTime() && (days.length === 0 || days.includes(day))) return at.toISOString();
  }
  return new Date(after.getTime() + 7 * 86_400_000).toISOString();
}

const WEEKDAYS: Schedule = { kind: "daily", hour: 9, minute: 0, days: [1, 2, 3, 4, 5] };

let automations: Automation[] = [
  {
    id: "au1",
    name: "Morning summary",
    prompt: "Look at yesterday's commits and write a short summary of what changed and what looks risky.",
    project_dir: SHOP,
    target: { provider: "claude", model: "opus", effort: "high" },
    profile: null,
    permission: "ask",
    isolation: "auto",
    schedule: WEEKDAYS,
    enabled: true,
    last_run: minutesAgo(95),
    last_thread: "t8",
    next_run: nextRun(WEEKDAYS, new Date()),
  },
  {
    id: "au2",
    name: "Watch the payment errors",
    prompt: "/check-errors and tell me if anything new turned up in the payment log",
    project_dir: API,
    target: null,
    profile: "coder",
    permission: "full_auto",
    isolation: "folder",
    schedule: { kind: "every", minutes: 30 },
    enabled: true,
    last_run: null,
    last_thread: null,
    next_run: inMinutes(12),
  },
  {
    id: "au3",
    name: "Tidy the meeting notes",
    prompt: "Sort this week's notes by date and list the open questions at the top.",
    project_dir: NOTES,
    target: { provider: "codex", model: "gpt-6.1-sol", effort: "medium" },
    profile: null,
    permission: "accept_edits",
    isolation: "auto",
    schedule: { kind: "daily", hour: 18, minute: 30, days: [1, 3] },
    enabled: false,
    last_run: null,
    last_thread: null,
    next_run: null,
  },
];

/** The engine's checks on an automation, each refusal a sentence. */
function automationRefusal(automation: Automation): string | null {
  if (automation.name.trim() === "") return "An automation needs a name.";
  if (automation.prompt.trim() === "") return "An automation needs something to do.";
  if (automation.project_dir.trim() === "" || /missing/i.test(automation.project_dir)) {
    return `The folder ${automation.project_dir} does not exist.`;
  }
  const schedule = automation.schedule;
  if (schedule.kind === "every" && schedule.minutes < MIN_MINUTES) {
    return `An automation cannot run more often than every ${MIN_MINUTES} minutes.`;
  }
  if (schedule.kind === "daily" && (schedule.hour > 23 || schedule.minute > 59)) return "That is not a time of day.";
  if (schedule.kind === "daily" && (schedule.days ?? []).some((day) => day < 1 || day > 7)) {
    return "The days are numbered 1 (Monday) to 7 (Sunday).";
  }
  if (schedule.kind === "once" && automation.enabled && !automation.last_run) {
    const time = Date.parse(schedule.at);
    if (Number.isNaN(time) || time <= Date.now()) return "Choose a date and time in the future.";
  }
  if (automation.profile && !profiles.some((profile) => profile.alias === automation.profile)) {
    return `There is no Model Profile called ${automation.profile}.`;
  }
  return null;
}

/**
 * `?old` in the address: the engine and the program are from before search,
 * pins, usage, bringing in chats, attachments, tool servers and automations.
 */
const OLD = new URLSearchParams(location.search).has("old");
/** The engine can carry on by itself (capability `carry_on`); `?nocarry` starts with one from before (`octetMock.carryOn`). */
let carriesOn = !new URLSearchParams(location.search).has("nocarry");
/** The small model has a suggestion when asked (`octetMock.suggest(false)`: none this time). */
let suggests = true;
if (OLD) {
  // Such an engine marks no thread, and none was started by an automation.
  threads.delete("t8");
  delete threads.get("t6")!.meta.unread;
}
log(
  "t8",
  { type: "user_message", text: "Look at yesterday's commits and write a short summary of what changed and what looks risky." },
  { type: "turn_started", target: { provider: "claude", model: "opus", effort: "high" }, account: "a1" },
  {
    type: "assistant_message",
    text: "Yesterday had **4 commits** on `main`:\n\n- The checkout total is now rounded once, at the end.\n- Two dependency updates.\n- The dark theme toggle was added behind a setting.\n\nWorth a look: the rounding change has no test for totals above 1,000.",
  },
  { type: "turn_completed", stop: "completed" },
);
const OLD_ENGINE =
  "The running Octet engine is older than this window and does not know that action. Run `octet engine stop` and try again.";

/** How Antigravity's sign-in without a code goes in the preview (`octetMock.agyBrowser`). */
type AgyBrowser = "goes" | "no_browser" | "older" | "later";

/** About 160 characters around the first word found, on one line (`snippet` in the engine). */
function snippetOf(text: string, words: readonly string[]): string {
  const line = text.replace(/\s+/g, " ").trim();
  const lower = line.toLowerCase();
  const first = Math.min(...words.map((word) => lower.indexOf(word)).filter((at) => at !== -1));
  const start = Math.max(0, (Number.isFinite(first) ? first : 0) - 60);
  const end = Math.min(line.length, start + 160);
  return `${start > 0 ? "…" : ""}${line.slice(start, end)}${end < line.length ? "…" : ""}`;
}

function searchAll(query: string, includeArchived: boolean, pool?: Iterable<ThreadSnapshot>): SearchHit[] {
  const words = [...new Set(query.toLowerCase().split(/\s+/).filter((word) => word !== ""))];
  if (words.length === 0) return [];
  const has = (text: string) => words.every((word) => text.toLowerCase().includes(word));
  const where = (pool ? [...pool] : [...threads.values(), ...(includeArchived ? archived.values() : [])])
    .filter((snapshot) => snapshot.meta.parent === null)
    .sort((a, b) => Date.parse(b.meta.updated_at) - Date.parse(a.meta.updated_at));
  const hits: SearchHit[] = [];
  for (const { meta } of where) {
    const mine: SearchHit[] = [];
    const hit = (seq: number | null, text: string, ts: string) =>
      mine.push({ thread: meta.id, title: meta.title, project_dir: meta.project_dir, seq, snippet: snippetOf(text, words), ts });
    if (has(meta.title)) hit(null, meta.title, meta.updated_at);
    for (const event of live(events.get(meta.id) ?? [])) {
      const said = event.kind.type === "user_message" || event.kind.type === "assistant_message" ? event.kind.text : null;
      if (said !== null && typeof event.seq === "number" && has(said)) hit(event.seq, said, event.ts);
    }
    hits.push(...mine.slice(0, 3));
  }
  return hits.slice(0, 50);
}

/** The conversation as a Markdown document (`export` in the engine). */
function markdownOf(snapshot: ThreadSnapshot): string {
  const { meta } = snapshot;
  const day = (when: string) => when.slice(0, 10);
  const lines = [
    `# ${meta.title}`,
    "",
    `${meta.project_dir} · ${meta.target.model} · ${day(meta.created_at)} to ${day(meta.updated_at)}`,
  ];
  const all = live(events.get(meta.id) ?? []);
  for (const { kind } of all) {
    if (kind.type === "user_message") lines.push("", "## You", "", kind.text);
    else if (kind.type === "assistant_message") lines.push("", "## AI", "", kind.text);
    else if (kind.type === "tool_call") {
      const input = (kind.input ?? {}) as Record<string, unknown>;
      const what = Object.values(input).find((value) => typeof value === "string") ?? "";
      lines.push("", `> Tool: ${kind.name}${what === "" ? "" : ` ${String(what)}`}`);
    } else if (kind.type === "tool_result" && kind.is_error === true) {
      lines.push(`> Failed: ${(kind.output ?? "").split("\n")[0]}`);
    } else if (kind.type === "info") lines.push("", `*${kind.text}*`);
    else if (kind.type === "rewound") lines.push("", "*Went back to an earlier message.*");
  }
  return lines.join("\n") + "\n";
}

// ───────────────────────── usage history ─────────────────────────

/** `?fresh` in the address: nothing has been used yet. */
const FRESH = new URLSearchParams(location.search).has("fresh");

function dateOf(daysAgo: number): string {
  const when = new Date();
  when.setDate(when.getDate() - daysAgo);
  const two = (value: number) => String(value).padStart(2, "0");
  return `${when.getFullYear()}-${two(when.getMonth() + 1)}-${two(when.getDate())}`;
}

/** Thirty days of made-up usage on three providers, the same on every load. */
function usageDays(): UsageDay[] {
  if (FRESH) return [];
  let seed = 7;
  const random = () => {
    seed = (seed * 1103515245 + 12345) % 2147483648;
    return seed / 2147483648;
  };
  const days: UsageDay[] = [];
  for (let back = 29; back >= 0; back--) {
    const rows: UsageTotal[] = [];
    const row = (provider: string, model: string, account: string, chance: number, size: number, price: number | null) => {
      if (random() > chance) return;
      const turns = 1 + Math.floor(random() * 9);
      const input = Math.round(turns * size * (0.6 + random()));
      const output = Math.round(input * (0.05 + random() * 0.08));
      rows.push({
        provider,
        model,
        account,
        turns,
        input_tokens: input,
        output_tokens: output,
        cost_usd: price === null ? null : Math.round(((input + output * 5) / 1_000_000) * price * 100) / 100,
      });
    };
    // Weekends are quiet.
    const when = new Date();
    when.setDate(when.getDate() - back);
    const quiet = when.getDay() === 0 || when.getDay() === 6 ? 0.35 : 1;
    row("claude", "opus", "a1", 0.9 * quiet, 42_000, null);
    row("claude", "sonnet", "a1", 0.4 * quiet, 18_000, null);
    row("claude", "opus", "a2", 0.5 * quiet, 30_000, null);
    row("codex", "gpt-6.1-sol", "a3", 0.6 * quiet, 26_000, null);
    row("openrouter", "moonshotai/kimi-k3", "a4", 0.45 * quiet, 15_000, 0.6);
    if (rows.length > 0) days.push({ date: dateOf(back), rows });
  }
  return days;
}

const USAGE = usageDays();

/**
 * What another computer used: a share of this computer's sample days, on its
 * own accounts (`accounts`: this computer's account id → its own there; a
 * row of an account it does not have is left out).
 */
function usageThere(period: number, share: number, accounts: Readonly<Record<string, string>>): UsageHistory {
  const days = USAGE.flatMap((day) => {
    const rows = day.rows.flatMap((row) => {
      const account = accounts[row.account ?? ""];
      if (account === undefined) return [];
      return [
        {
          ...row,
          account,
          turns: Math.max(1, Math.round(row.turns * share)),
          input_tokens: Math.round(row.input_tokens * share),
          output_tokens: Math.round(row.output_tokens * share),
          cost_usd: typeof row.cost_usd === "number" ? Math.round(row.cost_usd * share * 100) / 100 : row.cost_usd,
        },
      ];
    });
    return rows.length === 0 ? [] : [{ date: day.date, rows }];
  });
  return usageHistory(period, days);
}

function usageHistory(period: number, of: readonly UsageDay[] = USAGE): UsageHistory {
  const first = dateOf(Math.max(1, period) - 1);
  const days = of.filter((day) => day.date >= first);
  const groups = new Map<string, UsageTotal>();
  for (const day of days) {
    for (const row of day.rows) {
      const key = `${row.provider}\n${row.model}\n${row.account ?? ""}`;
      const sum = groups.get(key) ?? { ...row, turns: 0, input_tokens: 0, output_tokens: 0, cost_usd: null };
      sum.turns += row.turns;
      sum.input_tokens += row.input_tokens;
      sum.output_tokens += row.output_tokens;
      if (typeof row.cost_usd === "number") sum.cost_usd = Math.round(((sum.cost_usd ?? 0) + row.cost_usd) * 100) / 100;
      groups.set(key, sum);
    }
  }
  const size = (row: UsageTotal) => row.input_tokens + row.output_tokens;
  return { days, totals: [...groups.values()].sort((a, b) => size(b) - size(a)) };
}

// ───────────────────────── chats of other programs ─────────────────────────

/** A project folder that was deleted since the chat. */
const GONE = "C:\\Users\\sam\\Projects\\old-landing-page";

const IMPORTABLE: (ImportableChat & { said: [string, string][] })[] = [
  {
    source: "claude",
    id: "5f1c2a9e-0b7d-4c1e-9a53-2d6f8e417b10",
    title: "Speed up the product search",
    project_dir: SHOP,
    updated_at: minutesAgo(60 * 5),
    messages: 4,
    said: [
      ["The product search takes two seconds. Why?", "Every search reads the whole product table. An index on the name and the category would make it a few milliseconds."],
      ["Add the index.", "Added in a new migration, `2026_add_product_search_index`. The search now takes about 8 ms on your sample data."],
    ],
  },
  {
    source: "codex",
    id: "rollout-2026-11-14T09-12-44-a81b",
    title: "Write tests for the invoice numbers",
    project_dir: API,
    updated_at: minutesAgo(60 * 28),
    messages: 6,
    said: [
      ["Write tests for how invoice numbers are made.", "I added six tests covering the yearly reset, the prefix and the gap check."],
      ["One of them fails on January 1st.", "Right: the reset used the server's time zone. It now uses the company's, and the test passes."],
      ["Good. Run all of them once more.", "All 48 tests pass."],
    ],
  },
  {
    source: "claude",
    id: "c07e11d4-88a2-4f6b-b3f0-71e9a5c2d4e8",
    title: "Explain how the queue worker retries",
    project_dir: API,
    updated_at: minutesAgo(60 * 24 * 3),
    messages: 2,
    said: [["How does the queue worker retry a failed job?", "It waits 5, 25 and 125 seconds, then puts the job aside and writes a line to the log."]],
  },
  {
    source: "claude",
    id: "9b3d6f02-4e17-4a8c-8d21-f0c5b7e6a913",
    title: "New landing page for the spring sale",
    project_dir: GONE,
    updated_at: minutesAgo(60 * 24 * 12),
    messages: 8,
    said: [["Make a landing page for the spring sale.", "Here is a first version with the three offers on top."]],
  },
  {
    source: "codex",
    id: "rollout-2026-10-30T16-40-02-77c3",
    title: "Clean up the meeting notes from October",
    project_dir: NOTES,
    updated_at: minutesAgo(60 * 24 * 17),
    messages: 4,
    said: [
      ["Put October's notes in order.", "Done: one file per meeting, with the decisions at the top of each."],
      ["List the open questions across all of them.", "There are five; I put them in `open-questions.md`."],
    ],
  },
  {
    source: "codex",
    id: "rollout-2026-10-21T11-05-19-0e9d",
    title: "What does this regular expression do?",
    project_dir: null,
    updated_at: minutesAgo(60 * 24 * 26),
    messages: 2,
    said: [["What does ^\\d{4}-\\d{2}$ match?", "A year and a month, like 2026-10, and nothing else."]],
  },
];

// ───────────────────────── what the sample threads changed ─────────────────────────

const INVOICE_PATCH = `diff --git a/src/mail/idempotency.ts b/src/mail/idempotency.ts
new file mode 100644
index 0000000..8d2c1aa
--- /dev/null
+++ b/src/mail/idempotency.ts
@@ -0,0 +1,14 @@
+import { createHash } from "node:crypto";
+
+import type { Invoice } from "../invoices/types";
+
+/**
+ * The same invoice always gets the same key, so the mail server can tell a
+ * second attempt from a second invoice.
+ */
+export function idempotencyKey(invoice: Invoice): string {
+  return createHash("sha256")
+    .update(invoice.id + ":" + invoice.revision)
+    .digest("hex")
+    .slice(0, 32);
+}
diff --git a/src/mail/sendInvoice.ts b/src/mail/sendInvoice.ts
index 51c0a3e..e7f4b92 100644
--- a/src/mail/sendInvoice.ts
+++ b/src/mail/sendInvoice.ts
@@ -1,9 +1,10 @@
 import { mailer } from "./mailer";
+import { idempotencyKey } from "./idempotency";
 import { renderInvoice } from "../invoices/render";
 import type { Invoice } from "../invoices/types";

-const TIMEOUT_MS = 5_000;
-const ATTEMPTS = 3;
+const TIMEOUT_MS = 20_000;
+const ATTEMPTS = 2;

 export interface SendResult {
   delivered: boolean;
@@ -24,15 +25,19 @@ export async function sendInvoice(invoice: Invoice): Promise<SendResult> {
   const body = await renderInvoice(invoice);
+  const key = idempotencyKey(invoice);
   let lastError: unknown = null;

   for (let attempt = 1; attempt <= ATTEMPTS; attempt++) {
     try {
-      await mailer.send({ to: invoice.customer.email, subject: subjectFor(invoice), body }, { timeout: TIMEOUT_MS });
+      await mailer.send(
+        { to: invoice.customer.email, subject: subjectFor(invoice), body },
+        { timeout: TIMEOUT_MS, headers: { "Idempotency-Key": key } },
+      );
       return { delivered: true, attempts: attempt };
     } catch (err) {
-      // A slow answer is treated like a failure and the mail is sent again.
       lastError = err;
+      if (!isTimeout(err)) break;
     }
   }

   return { delivered: false, attempts: ATTEMPTS, error: lastError };
 }
@@ -52,3 +57,7 @@ function subjectFor(invoice: Invoice): string {
   const month = invoice.period.toLocaleString("en", { month: "long" });
   return "Your invoice for " + month;
 }
+
+function isTimeout(err: unknown): boolean {
+  return err instanceof Error && err.name === "TimeoutError";
+}
\\ No newline at end of file
diff --git a/src/mail/legacyRetry.ts b/src/mail/legacyRetry.ts
deleted file mode 100644
index 77aa0c1..0000000
--- a/src/mail/legacyRetry.ts
+++ /dev/null
@@ -1,9 +0,0 @@
-// Kept for the old queue worker; nothing calls it any more.
-export async function retry<T>(work: () => Promise<T>, times: number): Promise<T> {
-  let last: unknown;
-  for (let i = 0; i < times; i++) {
-    try { return await work(); } catch (err) { last = err; }
-  }
-  throw last;
-}
-
diff --git a/docs/mail.md b/docs/sending-invoices.md
similarity index 86%
rename from docs/mail.md
rename to docs/sending-invoices.md
index 3f1b2c4..a90e77d 100644
--- a/docs/mail.md
+++ b/docs/sending-invoices.md
@@ -4,4 +4,5 @@ ## Retries

-Sending is tried three times, five seconds apart.
+Sending is tried twice. Every attempt carries the same key, so a mail that
+went through the first time is not delivered again.

 See the mail server's own notes for its limits.
`;

const ROUNDING_PATCH = `diff --git a/src/cart/total.ts b/src/cart/total.ts
index 83db48f..bf2a1c3 100644
--- a/src/cart/total.ts
+++ b/src/cart/total.ts
@@ -11,7 +11,6 @@ import type { Line } from "./line";

 export function total(lines: Line[]): number {
-  let sum = 0;
-  for (const line of lines) sum += line.price * (1 + line.taxRate);
-  return Math.round(sum * 100) / 100;
+  const cents = lines.reduce((sum, line) => sum + lineCents(line), 0);
+  return cents / 100;
 }

`;

/** A change too large to send whole: the engine cuts it off somewhere. */
function largePatch(): string {
  const lines = Array.from({ length: 900 }, (_, index) => {
    const name = `--product-${String(index + 1).padStart(3, "0")}`;
    const colour = `hsl(${(index * 7) % 360} 60% ${40 + (index % 20)}%)`;
    return `+  ${name}: ${colour}; /* generated from the brand palette, do not edit by hand */`;
  });
  const head = [
    "diff --git a/src/theme/tokens.css b/src/theme/tokens.css",
    "new file mode 100644",
    "index 0000000..1c2d3e4",
    "--- /dev/null",
    "+++ b/src/theme/tokens.css",
    "@@ -0,0 +1,1400 @@",
    "+:root {",
  ];
  return ROUNDING_PATCH + [...head, ...lines].join("\n") + "\n";
}

const diffs = new Map<string, DiffView>([
  [
    "t1",
    {
      files: [
        { path: "src/cart/total.ts", status: "modified" },
        { path: "src/theme/tokens.css", status: "added" },
        { path: "src/theme/dark.css", status: "added" },
      ],
      patch: largePatch(),
      truncated: true,
      work_dir: SHOP,
      branch: null,
      base: "4c1d9e7",
      uncommitted: true,
    },
  ],
  [
    "t3",
    {
      files: [{ path: "src/cart/total.ts", status: "modified" }],
      patch: ROUNDING_PATCH,
      truncated: false,
      work_dir: SHOP,
      branch: null,
      base: "4c1d9e7",
      uncommitted: true,
    },
  ],
  [
    "t4",
    {
      files: [
        { path: "src/mail/idempotency.ts", status: "added" },
        { path: "src/mail/sendInvoice.ts", status: "modified" },
        { path: "src/mail/legacyRetry.ts", status: "deleted" },
        { path: "docs/sending-invoices.md", status: "renamed" },
      ],
      patch: INVOICE_PATCH,
      truncated: false,
      work_dir: `${COPIES}\\t4`,
      branch: "octet/why-are-invoices-sent-twice-7be21f04",
      base: "4c1d9e7",
      uncommitted: true,
    },
  ],
]);

// ───────────────────────── what changed in each step (capability `step_changes`) ─────────────────────────

/** The engine's sentences (`workspace.rs`). */
const NOT_A_STEP = "That is not a step of this thread.";
const NO_STEPS_YET = "This thread has no messages yet, so it has no steps.";
const NO_RECORDS =
  "Octet did not record this thread's files before each message (it was brought in from elsewhere, or it started before Octet kept such records), so its steps cannot be shown one by one.";

/**
 * The files each step of a sample thread changed, by the `seq` of its
 * message. "Why are invoices sent twice?" has three steps: the question
 * (nothing changed), the fix, and the docs. Other threads' steps are their
 * recorded messages, the last one with everything the thread changed.
 */
const STEP_FILES = new Map<string, ReadonlyMap<number, readonly string[]>>([
  [
    "t4",
    new Map([
      [0, []],
      [4, ["src/mail/idempotency.ts", "src/mail/sendInvoice.ts", "src/mail/legacyRetry.ts"]],
      [11, ["docs/sending-invoices.md"]],
    ]),
  ],
]);

/** The part of a patch about these files (one `diff --git` block per file). */
function patchFor(patch: string, paths: readonly string[]): string {
  return patch
    .split(/(?=^diff --git )/m)
    .filter((block) => paths.some((path) => block.startsWith("diff --git ") && block.split("\n", 1)[0]!.endsWith(` b/${path}`)))
    .join("");
}

// ───────────────────────── skills, commands, rules and memory ─────────────────────────

const skill = (name: string, description: string, source = "built-in"): Omit<SkillInfo, "enabled"> => ({
  name,
  description,
  source,
});

const BUILT_IN_SKILLS = [
  skill("brainstorm", "Turn a rough idea into a clear written spec by asking the user questions one at a time; use when a request is vague or new, before any planning or building."),
  skill("plan", "Write a step-by-step implementation plan naming files, order and checks, then wait for approval; use before any change that touches several files or is hard to undo."),
  skill("tdd", "Build behaviour test-first in a loop of failing test, least code to pass, tidy up; use when adding a feature or fixing a bug in code that has, or can have, automated tests."),
  skill("debug", "Find and fix the real cause of a failure by reproducing, isolating, explaining, fixing and confirming; use for any bug, failing test, crash or unexpected behaviour."),
  skill("verify", "Check that work really works by running it and its tests and showing the evidence; use before saying anything is done, fixed, passing or ready."),
  skill("review", "Review the current changes for bugs, missed edge cases and maintainability and report findings by severity with file and line, without editing; use when asked to review."),
  skill("ship", "Prepare finished work for merging with pre-merge checks, clean commits and a clear pull-request description; use when the user asks to commit, wrap up or ship changes."),
  skill("docs", "Write or update the README, usage docs and code comments so they match the code as it is now; use when documentation is missing, out of date or requested."),
  skill("frontend-design", "Design or restyle user interfaces so they look deliberate, with clear hierarchy, spacing, type, colour, states and accessibility; use when building or changing any screen or component."),
  skill("create-skill", "Help the user write their own skill or agent file for Octet, with the right location, front matter and a short tested body; use when asked to create, edit or fix one."),
];
const USER_SKILLS = [
  skill("plain-words", "Explain what was done without jargon, for someone who does not code; use for every summary.", "user"),
  // Its folder holds sample videos: too big to go to the other computers.
  {
    ...skill("video-notes", "Write notes on a screen recording, with the times things happen; use for any video.", "user"),
    too_big_to_share: true,
  },
];
/** Skills that live in one project's own folder. */
const PROJECT_SKILLS = new Map([
  [
    SHOP,
    [
      skill(
        "release-notes",
        "Write the shop's release notes in the house style from the changes since the last release; use before every release.",
        "project",
      ),
    ],
  ],
]);

/** What can be typed as `/name` besides the skills. */
const COMMANDS: CommandInfo[] = [
  { name: "init", description: "Study this project and write its AGENTS.md", kind: "command", source: "built-in" },
  { name: "standup", description: "Summarise what changed in this project since yesterday", kind: "command", source: "user" },
  { name: "tidy", description: "Remove unused code and files, then run the checks", kind: "command", source: "project" },
];

const BUILT_IN_AGENTS = [
  { name: "explorer", description: "Finds where things are in a codebase and reports back", read_only: true },
  { name: "code-reviewer", description: "Reviews changes for bugs, edge cases and maintainability", read_only: true },
  { name: "debugger", description: "Reproduces a problem, finds the root cause, fixes it", read_only: false },
];

// ── The files behind the lists (`library_edit`): what Octet comes with, the
// person's own (a file of one of Octet's names replaces it), a project's. ──

interface LibraryFile {
  name: string;
  description: string;
  body: string;
  agent?: LibraryAgent;
  too_big_to_share?: boolean;
}

/** Words for a file's body where the pretend engine has none of its own. */
const bodyOf = (name: string, description: string) =>
  `# ${name}\n\n${description.replace(/; use .*$/, ".")}\n\n1. Read what is there first.\n2. Do the work in small steps, saying each one.\n3. Show what you saw at the end.\n`;

const shipped: Record<LibraryKind, LibraryFile[]> = {
  skill: BUILT_IN_SKILLS.map((entry) => ({ name: entry.name, description: entry.description, body: bodyOf(entry.name, entry.description) })),
  command: COMMANDS.filter((entry) => entry.source === "built-in").map((entry) => ({
    name: entry.name,
    description: entry.description,
    body: "Read this project and write an AGENTS.md: what it is, how to build and test it, and its conventions.\n",
  })),
  agent: BUILT_IN_AGENTS.map((entry) => ({
    name: entry.name,
    description: entry.description,
    body: bodyOf(entry.name, entry.description),
    agent: { model: null, effort: null, read_only: entry.read_only },
  })),
};
/** The person's own files, by kind and name. */
const ownFiles: Record<LibraryKind, Map<string, LibraryFile>> = {
  skill: new Map(
    USER_SKILLS.map((entry): [string, LibraryFile] => [
      entry.name,
      {
        name: entry.name,
        description: entry.description,
        body: bodyOf(entry.name, entry.description),
        ...("too_big_to_share" in entry ? { too_big_to_share: true } : {}),
      },
    ]),
  ),
  command: new Map(
    COMMANDS.filter((entry) => entry.source === "user").map((entry): [string, LibraryFile] => [
      entry.name,
      { name: entry.name, description: entry.description, body: "List the commits since yesterday morning and say in plain words what each one changed.\n" },
    ]),
  ),
  agent: new Map(),
};
/** One project's own files (they are changed in the project, not here). */
function projectFiles(kind: LibraryKind, project: string | null | undefined): LibraryFile[] {
  if (kind === "skill") {
    return (project ? (PROJECT_SKILLS.get(project) ?? []) : []).map((entry) => ({ name: entry.name, description: entry.description, body: bodyOf(entry.name, entry.description) }));
  }
  if (kind === "command") {
    return COMMANDS.filter((entry) => entry.source === "project").map((entry) => ({
      name: entry.name,
      description: entry.description,
      body: "Find code and files nothing uses, remove them, then run the checks.\n",
    }));
  }
  return project === SHOP
    ? [
        {
          name: "shop-tester",
          description: "Clicks through the shop's checkout in a browser and reports what breaks",
          body: bodyOf("shop-tester", "Clicks through the shop's checkout in a browser and reports what breaks"),
          agent: { model: null, effort: null, read_only: true },
        },
      ]
    : [];
}

const REMOVED_KEY: Record<LibraryKind, keyof RemovedBuiltins> = { agent: "agents", skill: "skills", command: "commands" };
const removedNames = (kind: LibraryKind): string[] => settings.removed_builtins?.[REMOVED_KEY[kind]] ?? [];
/** Record the removed ones of a kind in the settings (left out when there are none). */
function setRemoved(kind: LibraryKind, names: string[]): void {
  const removed: RemovedBuiltins = { ...settings.removed_builtins, [REMOVED_KEY[kind]]: [...new Set(names)].sort() };
  if (names.length === 0) delete removed[REMOVED_KEY[kind]];
  const next: Settings = { ...settings, removed_builtins: removed };
  if (Object.keys(removed).length === 0) delete next.removed_builtins;
  settings = next;
}
const ships = (kind: LibraryKind, name: string) => shipped[kind].some((file) => file.name === name);

/** One as a list shows it, with where it comes from. */
interface Listed extends LibraryFile {
  source: "built-in" | "user" | "project";
  builtin: boolean;
  changed: boolean;
}

/** What a list of a kind holds for a project folder, in its order: Octet's own (as changed), the person's, the project's. */
function libraryList(kind: LibraryKind, project: string | null | undefined): Listed[] {
  const removed = new Set(removedNames(kind));
  const own = ownFiles[kind];
  const builtins = shipped[kind]
    .filter((file) => !removed.has(file.name))
    .map((file): Listed => {
      const mine = own.get(file.name);
      return mine ? { ...mine, source: "user", builtin: true, changed: true } : { ...file, source: "built-in", builtin: true, changed: false };
    });
  const mine = [...own.values()]
    .filter((file) => !ships(kind, file.name))
    .map((file): Listed => ({ ...file, source: "user", builtin: false, changed: false }));
  // As the engine: `builtin` says Octet ships one of the name, also for a project's own.
  const project_ = projectFiles(kind, project).map((file): Listed => ({ ...file, source: "project", builtin: ships(kind, file.name), changed: false }));
  return [...builtins, ...mine, ...project_];
}

/** As the engine lists a skill or command saved without a description: its instructions' first line (at most 100). */
function listedDescription(entry: Listed): string {
  if (entry.description.trim() !== "") return entry.description;
  const line =
    entry.body
      .split("\n")
      .map((text) => text.trim().replace(/^#+/, "").trim())
      .find((text) => text !== "") ?? "";
  return line.length > 100 ? `${line.slice(0, 100)}…` : line;
}

function itemOf(kind: LibraryKind, entry: Listed): LibraryItem {
  return {
    kind,
    name: entry.name,
    description: entry.description,
    body: entry.body,
    source: entry.source,
    builtin: entry.builtin,
    changed: entry.changed,
    ...(kind === "agent" ? { agent: entry.agent ?? { model: null, effort: null, read_only: true } } : {}),
  };
}

/** `builtin`/`changed` as a list says them (left out when false), by an engine that can change them. */
const flags = (entry: Listed, edits: boolean) =>
  edits ? { ...(entry.builtin ? { builtin: true } : {}), ...(entry.changed ? { changed: true } : {}) } : {};

function skillsFor(project: string | null | undefined, edits = false): SkillInfo[] {
  const off = new Set(settings.disabled_skills ?? []);
  return libraryList("skill", project).map((entry) => ({
    name: entry.name,
    description: listedDescription(entry),
    source: entry.source,
    ...(entry.too_big_to_share ? { too_big_to_share: true } : {}),
    ...flags(entry, edits),
    enabled: !off.has(entry.name),
  }));
}

function commandsFor(project: string | null | undefined, edits = false): CommandInfo[] {
  return libraryList("command", project).map((entry) => ({
    name: entry.name,
    description: listedDescription(entry),
    kind: "command",
    source: entry.source,
    ...flags(entry, edits),
  }));
}

function agentsFor(project: string | null | undefined, edits = false): AgentInfo[] {
  return libraryList("agent", project).map((entry) => ({
    name: entry.name,
    description: entry.description,
    model: entry.agent?.model ?? null,
    effort: entry.agent?.effort ?? null,
    read_only: entry.agent?.read_only ?? true,
    source: entry.source,
    model_setting: settings.agent_models[entry.name] ?? null,
    ...flags(entry, edits),
  }));
}

/** The requests of `library_edit`, as the engine answers them; `undefined` for any other request. */
function libraryAnswer(req: Request): Response | undefined {
  if (typeof req !== "object") return undefined;
  const find = (kind: LibraryKind, name: string, project: string | null | undefined) =>
    libraryList(kind, project).find((entry) => entry.name === name);
  // The engine's own sentences (`crates/octet-routing/src/library.rs`).
  const noSuch = (kind: LibraryKind, name: string) => new Error(`There is no ${kind} called "${name}".`);
  if ("library_read" in req) {
    const { kind, name, project } = req.library_read;
    const found = find(kind, name, project);
    if (!found) throw noSuch(kind, name);
    return { library_item: itemOf(kind, found) };
  }
  if ("library_save" in req) {
    const { kind, name, was, description, body, agent } = req.library_save;
    if (name.trim() === "") throw new Error(`Give the ${kind} a name.`);
    if (body.trim() === "") throw new Error("Write its instructions.");
    if (was !== undefined && was !== name && find(kind, was, null) === undefined) throw noSuch(kind, was);
    if (!nameKeepsRule(name)) throw new Error(NAME_RULE);
    const own = ownFiles[kind];
    // A new one, or one renamed, onto a name another of the kind has is refused (it would be written
    // over); otherwise a save is the change of the one of that name.
    const renamed = was !== undefined && was !== name;
    if ((req.library_save.new === true || renamed) && find(kind, name, null) !== undefined) throw new Error(nameTaken(kind));
    const before = own.get(was ?? name);
    if (was !== undefined && was !== name) {
      own.delete(was);
      // Renamed, one of Octet's own is gone under its old name.
      if (ships(kind, was)) setRemoved(kind, [...removedNames(kind), was]);
    }
    own.set(name, {
      ...(before?.too_big_to_share ? { too_big_to_share: true } : {}),
      name,
      description,
      body,
      ...(kind === "agent" ? { agent: agent ?? { model: null, effort: null, read_only: true } } : {}),
    });
    setRemoved(kind, removedNames(kind).filter((entry) => entry !== name));
    return { library_item: itemOf(kind, find(kind, name, null)!) };
  }
  if ("library_delete" in req) {
    const { kind, name, project } = req.library_delete;
    // With the project, its own item of that name is refused by the engine itself.
    if (project !== undefined && find(kind, name, project)?.source === "project") {
      throw new Error("This one belongs to the project: remove its file there.");
    }
    const own = ownFiles[kind].delete(name);
    if (!own && !ships(kind, name)) throw noSuch(kind, name);
    if (ships(kind, name)) setRemoved(kind, [...removedNames(kind), name]);
    return "ok";
  }
  if ("library_restore" in req) {
    const { kind, name } = req.library_restore;
    if (name === undefined) {
      setRemoved(kind, []);
      return "ok";
    }
    if (!ships(kind, name)) throw new Error(`Octet does not come with a ${kind} called "${name}".`);
    ownFiles[kind].delete(name);
    setRemoved(kind, removedNames(kind).filter((entry) => entry !== name));
    return "ok";
  }
  return undefined;
}

/** Octet's own working rules as the engine ships them (`builtin/house-rules.md`: six points, none about sub-agents). */
const BUILT_IN_RULES = `# House rules

These rules apply to all work in Octet, whatever the task.

1. **Understand before changing.** Read the code, files and instructions the request touches before you edit anything. If the request can be read in two ways that lead to different work, ask which one is meant.

2. **Keep it simple.** Choose the most direct solution that fully does the job. Follow the conventions the project already uses. Do not add options, layers or dependencies nobody asked for.

3. **Make small, targeted changes.** Change only what the request needs. Leave unrelated code, formatting and files alone. If you notice another problem, mention it instead of fixing it unasked.

4. **Prove it works before saying it is done.** Run the code and the tests and look at the real result. "It should work" is not a result.

5. **Explain in plain language.** Say what you did and why in short, ordinary sentences. Lead with the outcome. Explain any technical term you cannot avoid.

6. **Say plainly what you could not do or check.** If a step failed, was skipped or could not be verified, say so clearly and near the top of your answer. Never report success you have not seen.
`;
/** The user's own version of the rules, when they wrote one. */
let ownRules: string | null = null;

const memories = new Map<string, string>([
  [
    SHOP,
    "- Prices are whole cents everywhere; never use decimals for money.\n- Run the tests with `npm test -- --run`.\n- The product pages must work without JavaScript.\n",
  ],
  [
    API,
    "- Invoices are sent by the queue worker, not by the web server.\n- Staging uses the mail sandbox; real mail only leaves from production.\n",
  ],
]);

const pause = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

/** How long the pretend AI programs take to say an account's limits (`octetMock.usageCheck` changes it). */
let usageCheckWait: number | "fail" | "signed_out" | "no_answer" = 1200;

/**
 * As the engine's `usage_check::can_check`: a Claude Code, Codex or Antigravity subscription
 * can be asked without a thread, and an OpenRouter or Moonshot API key can be asked for spend/balance.
 */
function checksUsage(provider: string, kind: Account["kind"]): boolean {
  if (kind === "subscription") {
    return provider === "claude" || provider === "codex" || provider === "antigravity";
  }
  return provider === "openrouter" || provider === "moonshot-api";
}

/** What a check reads for a checkable API-key account's spend or balance. */
function freshSpend(account: Account): AccountSpend | null | undefined {
  if (account.provider === "openrouter") {
    const limit = account.spend?.limit ?? 50;
    const used =
      account.spend?.used !== undefined && account.spend.used !== null
        ? Math.min(limit, account.spend.used + 0.5)
        : 12.5;
    return { used, limit, remaining: Math.max(0, limit - used), currency: "USD", period: "monthly" };
  }
  if (account.provider === "moonshot-api") {
    return { remaining: 42.5, currency: "USD" };
  }
  return account.spend;
}

/**
 * What a check reads for an account: a little more used than before (a new
 * account: a first reading); a limit that has reset starts again.
 */
function freshReading(account: Account): RateWindow[] {
  // Antigravity's status line: Gemini's own limits and the other models' (the window `quota` a
  // reached limit left goes).
  if (account.provider === "antigravity" && account.usage.every((window) => window.name === "quota")) {
    return [
      { name: "5 hour", used_percent: 25, resets_at: inMinutes(3 * 60) },
      { name: "weekly", used_percent: 10, resets_at: inMinutes(5 * 24 * 60) },
      { name: "5 hour (other models)", used_percent: 0, resets_at: null },
      { name: "weekly (other models)", used_percent: 50, resets_at: inMinutes(3 * 24 * 60) },
    ];
  }
  if (account.usage.length === 0) {
    return [
      { name: "5 hour", used_percent: 12, resets_at: inMinutes(4 * 60 + 10) },
      { name: "weekly", used_percent: 30, resets_at: inMinutes(5 * 24 * 60) },
    ];
  }
  const now = Date.now();
  return account.usage.map((window) => {
    const reset = window.resets_at !== null && Date.parse(window.resets_at) <= now;
    const span = window.name.startsWith("5 hour") ? 5 * 60 : 7 * 24 * 60;
    return reset
      ? { ...window, used_percent: 3, resets_at: inMinutes(span) }
      : { ...window, used_percent: window.used_percent === null ? null : Math.min(100, window.used_percent + 2) };
  });
}

// ───────────────────────── tool servers ─────────────────────────

type SampleServer = Omit<McpServerInfo, "enabled" | "needs_trust">;

/** The user's own, as written down in Octet's folder. The values are never kept here. */
let ownServers: SampleServer[] = [
  {
    name: "github",
    source: "user",
    kind: "stdio",
    summary: "npx -y @modelcontextprotocol/server-github",
    env_keys: ["GITHUB_PERSONAL_ACCESS_TOKEN"],
  },
  { name: "notes-search", source: "user", kind: "http", summary: "https://notes.example.com/mcp", env_keys: ["Authorization"] },
];
/** The ones a project lists in its own `.mcp.json`. */
const PROJECT_SERVERS = new Map<string, SampleServer[]>([
  [
    SHOP,
    [
      {
        name: "shop-db",
        source: "project",
        kind: "stdio",
        summary: "node tools/db-server.js --read-only",
        env_keys: ["DATABASE_URL"],
      },
    ],
  ],
]);

function serversFor(project: string | null | undefined): McpServerInfo[] {
  const off = new Set(settings.disabled_mcp_servers ?? []);
  const fromProject = project ? (PROJECT_SERVERS.get(project) ?? []) : [];
  const trusted = project ? (settings.trusted_mcp_projects ?? []).includes(project) : false;
  // A project's entry wins over the user's of the same name.
  const mine = ownServers.filter((server) => !fromProject.some((other) => other.name === server.name));
  return [...mine, ...fromProject].map((server) => ({
    ...server,
    enabled: !off.has(server.name),
    needs_trust: server.source === "project" && !trusted,
  }));
}

// `?many` in the address: two of the untried programs and two more services
// are connected too, to see the screens with a long list.
if (new URLSearchParams(location.search).has("many")) {
  const connected = (id: string, provider: string, label: string, more: Partial<Account>): Account => ({
    id,
    provider,
    kind: "subscription",
    label,
    identity: null,
    usage: [],
    exhausted_until: null,
    paused: false,
    created_at: minutesAgo(300),
    ...more,
  });
  accounts.push(
    connected("a9", "cursor", "Cursor", { identity: "sam@example.com" }),
    connected("a6", "copilot", "GitHub Copilot", { identity: "sam-codes" }),
    connected("a7", "compatible", "Office server", { kind: "api_key", base_url: "https://models.office.example/v1" }),
    connected("a8", "anthropic", "Anthropic", { kind: "api_key", base_url: null }),
  );
  catalog.push(defaultOnly("cursor"), defaultOnly("copilot"), plainCatalog("compatible"));
  if (!catalog.some((entry) => entry.provider === "anthropic")) catalog.push(API_CATALOGS.anthropic!);
}

// ───────────────────────── Octet Connect: a second computer ─────────────────────────
//
// The preview plays a computer called "This PC" that has joined a Connect
// with one other computer in it: "Server", a Linux machine that is on.
// What the page asks with Server's id is answered from Server's own
// threads, accounts, models and profiles below; everything else stays this
// computer's.
//
// To see the other states, type in the browser's console:
//
//   octetMock.server("off")           Server is switched off
//   octetMock.server("unreachable")   Server is on, but this window cannot reach it
//   octetMock.server("on")            back to normal
//   octetMock.connect("down")         Connect itself cannot be reached
//   octetMock.connect("up")
//   octetMock.connect("stopped")      this computer was removed from the Connect: nothing is tried any more
//   octetMock.rights("look")          this device may only look at the others
//   octetMock.rights("everything")
//   octetMock.hub(true)               Connect itself runs on this computer
//
// Letting devices in (stage 6):
//
//   octetMock.approval(true)          new devices have to be let in after their pairing link
//   octetMock.public(true)            Connect is on a public address (so they always have to be)
//   octetMock.letMeIn()               this device waits after joining: it is let in
//   octetMock.refuseMe()              … it is refused
//   octetMock.tooLate()               … nobody let it in in time
//   octetMock.asks()                  a new computer asks to come in ("look": a window that may only
//                                     look; "raise": Kitchen tablet asks to be let do everything);
//                                     a name as second word
//   octetMock.askGone()               the first request goes away (decided elsewhere, or too late)
//   octetMock.tries(7, "203.0.113.9") refused tries in the last day (`0`: none)
//   octetMock.oldHub(true)            Connect is from before letting devices in
//   octetMock.attention()             what the notification said while the window was not in front
//
// Leaving and joining again work from the screen (any link that starts with
// `octet://join/` is taken). Opened with `?alone` in the address, the preview
// starts on a computer that has not joined a Connect.
//
// As with the program, the page is only told what changes: a machine that
// is already reached when the page starts listening gets no `connected`
// then; that it is reached is in `connectInfo()` (`reach: "up"`).

/** This computer's and Server's ids in the pretend Connect. */
export const MOCK_THIS_PC = "d_thispc7k2m9q";
export const MOCK_SERVER = "d_server4h8x1z";
const SERVER_VERSION = "0.3.0";
const SERVER_HOME = "/home/sam";
const SERVER_CAPABILITIES = [
  "terminals",
  "browser",
  "browser_servers",
  "browser_kept",
  "browser_download",
  "request_ids",
  "sign_in",
  "sign_in_again",
  "thread_sign_in",
  "extra_dirs",
  "side_question",
  "project_relocate",
  "draft_sync",
  "force_stop",
  "stay_on",
  "voice",
  "folders",
  "connect",
  "shared",
  "accounts_elsewhere",
  "projects",
  "project_send",
  "attachments",
  "adopt",
  "no_project",
  "pull_requests",
  "pr_extras",
  "alert_controls",
  "automation_extras",
  "synced_app_settings",
  "hard_queue",
  "promote_worktree",
  "pr_check_logs",
  "voice_cleanup",
  // Its programs' versions, updated from a device that may act there (an engine with `provider_install` takes `provider_update` so).
  "provider_updates",
  PROVIDER_INSTALL,
  // Its own secrets (see SERVER_SECRETS_START).
  SECRETS_KEPT,
  // Checking for and installing Octet's own updates on Server.
  "self_update",
  "port_forward",
  "computer_use",
  "tool_search",
];
const CONNECT_ADDRESS = "wss://server.tail7c21.ts.net";
const NOT_JOINED = "This computer has not joined a Connect.";
const NOT_PART = "That computer is not part of your Connect (any more).";
const CONNECT_LOST = "The connection to Connect was lost.";
/** What the program says once this computer was removed on the computer Connect runs on. */
const CONNECT_REMOVED = "This device was removed from Connect. Join again with a new pairing link.";
/** Connect's sentences for a device that waited to be let in (`octet_connect::hub`). */
const NOT_LET_IN = "This device was not let in.";
const LET_IN_TOO_LATE = "Nobody let this device in within ten minutes. Ask for a new pairing link.";
const NOT_IN_YET = "This device has not been let in yet.";
/** What the window says when Connect does not answer an ask it does not know (a Connect of before). */
const NO_ANSWER = "Connect did not answer.";
/** A code as both sides show it: `K7QM-2XFD` (no 0/O, 1/I/L to mix up). */
function letInCode(): string {
  const letters = "ABCDEFGHJKMNPQRSTUVWXYZ23456789";
  const pick = () => letters[Math.floor(Math.random() * letters.length)]!;
  return `${[0, 1, 2, 3].map(pick).join("")}-${[0, 1, 2, 3].map(pick).join("")}`;
}

/**
 * The pairing link the stand-in hands out: made up (the address of the
 * preview's Connect, a key and a code that are neither), and the squares of
 * its real QR code at level M, as `octet_connect::qr::squares` gives them
 * (`#` dark), so that the preview draws a code a phone could read.
 */
export const MOCK_PAIR_LINK =
  "octet://join/eyJhIjoid3NzOi8vc2VydmVyLnRhaWwxMjM0LnRzLm5ldCIsImsiOiJiVzlqYTJoMVltdGxlVzF2WTJ0b2RXSnJaWGx0YjJOcmFIVmlhMlY1Ylc5aiIsImMiOiJjMkZ0Y0d4bFkyOWtaWE5oYlhCc1pXTnZaR1Z6WVcxd2JHVmpiMlJsYzJGdCJ9";
export const MOCK_PAIR_ROWS = [
  "#######..##..##..#...#####...##.#..###.####...##..#######",
  "#.....#.....#####....#.###..###..#.#...##..###.#..#.....#",
  "#.###.#.#..##.####.#....#............##.#..#####..#.###.#",
  "#.###.#.#..#..#..#.#...#.#...####.#####....#...#..#.###.#",
  "#.###.#.#...#.##..#.#..##.#####.#....#..####.#.#..#.###.#",
  "#.....#.###.#.#..#..#.##.##...####....###..#.##...#.....#",
  "#######.#.#.#.#.#.#.#.#.#.#.#.#.#.#.#.#.#.#.#.#.#.#######",
  "........##....#.#..#.####.#...#.###.###...#..##..........",
  "#.#####..######.##....#..#######...###....##.##.#.#####..",
  "###..#..#..##..##.#..#.##....##..#...#.#.###...###...####",
  "##.##.#.#....#.#..#..#......######...###....###....##..#.",
  ".###...#..#..####.......##.#....#.##..####.###.......####",
  "..##..#.#...#...##...#.###..#.##..#.##...##..###.##..#.#.",
  "..####.#.##.#.#.#.##....#..####......#...###....##..#.#.#",
  "..###.##....###.##.##.####..#.#####...###...#.#..##..#.#.",
  "#....#.#.##.#...####.#..#...#..#.####.###....#..##.#.###.",
  "..#.#.#.#..##..#.#...##..#....##...###...###.####.....##.",
  "..####.#...####...##..####...###...###.####.#..##..##..#.",
  "#.#...#.###..#.#.#........##..#.....#..##.###....####..#.",
  ".#......#..##.##..###.#..#..#.###.....#.###.#.##.##.#.##.",
  "#.#...#.##.##..#.#.##.#..###.##..####.#...##.....#...#...",
  "#.#....##.#....#....#.####....###..#.#...###...##....#.##",
  ".#..###.##...#.##......##.#####..#..#..##.##.###.##..#.#.",
  ".##.#..#.##..##..#.....###.#.###....#.###.#.####.#.#####.",
  "..#..###....##.######.#.#.#........###...###.#..#.......#",
  ".......#.#..##..###....##.#.####.#.###.######..###.#####.",
  "..#######.#.##.#....###.#.#####...#...#..####...######.#.",
  "..#.#...##..###..#.#...####...#.#.##....###.#.###...###..",
  "....#.#.#..#..###...##.##.#.#.##.#######..##..#.#.#.##.##",
  "..###...#..###..#.#....####...##..#..#.#..#.....#...#..#.",
  "##.######.###.#..##......######.##.#..####...##.#####..#.",
  "..#.#..##.###..##..#.#.#.#..##..###.#.##.#.#.###.....###.",
  "#####.####......#.#.....#..#####...##.#...##.##.#####.#..",
  ".###.#.#.#..#...##.#.###......##.#.#.#..###....####......",
  ".#######.#.#.#.##.........##.####.#.#..#..#..#.###...####",
  "###.....##.#.#.#....####.##...###....####...##.#..#.###..",
  ".#...########.#.##...#.####..#.#.######....#.##.#.#......",
  "..#.##.#..#..##....#..####.#.##.....##...####...#....####",
  "....#######..#.#..##.##...#..####.####.##.......##.##....",
  ".##....#..#..#..#.#.#.##.#.#....###..#....######..##.##.#",
  ".##.###..#..#....#.#.#.#....#.##...####..#....#.#.#####..",
  "##..##.##.##......#.#.#.#.##.#..#..#.#..####......#...#..",
  "####..#...##.#.##.##...#..#.####...#..##..###..##....#.#.",
  "#..##....#..##.#.#.####.##.#.........#.#.##.#..##.#.####.",
  "#.#.#.#.####..#..#.##.#...#..#.##..##....#...##....###..#",
  ".#.#.#.....###..#.#....##.......#..#...####.#..#........#",
  "#.#..####..###.#..#.#.#.####.#.#####.###..######.#.#..##.",
  "#####...#....#...###...####.#.##.#..#.#.#########....##..",
  "......#..##..######..##..#######...###....##....#####.#.#",
  "........###...#.##.##..##.#...####.#.#..####....#...###.#",
  "#######...########.#.##.#.#.#.###...#......####.#.#.#..#.",
  "#.....#.#.######..#....#..#...#.###.#.#.#..##.###...#.#..",
  "#.###.#.#.##.#..##.###.#########.#.##.#......#..######..#",
  "#.###.#.#.##.#....#.##..#.###...#...##...##.#...#.#..#...",
  "#.###.#.##....###.....####...###..###..###..#####.#..##..",
  "#.....#..#.#..#.#...##..#..####.####.#.#...#.####...###..",
  "#######.#..######.#..##..#.##..#.######...##.#...##...##.",
];
/** Connect's sentence for a device that may only look. */
const LOOK_ONLY = "This device may only look. Managing devices needs a device that may do everything.";
/** What the stand-in says this computer calls itself. */
export const MOCK_COMPUTER_NAME = "SAM-DESKTOP";
const MAY_ONLY_LOOK = "This device may only look at Server. Nothing can be changed there from here.";
/** Starts on a computer that has not joined a Connect (`?alone`). */
const ALONE = new URLSearchParams(location.search).has("alone");
/**
 * The preview plays the phone app (`?phone`): a device that runs no threads,
 * with PC, Server, Laptop and Workshop in its Connect (see "the phone" below).
 */
const PHONE = new URLSearchParams(location.search).has("phone");
/** What the computer the preview plays is called: "This PC", or "PC" when the preview is the phone. */
const PC_NAME = PHONE ? "PC" : "This PC";
/** The requests that only read: what a device that may only look is allowed (as `Request::access` has it). */
const LOOKS = new Set([
  "thread_list",
  "pull_requests",
  "pull_request_details",
  "thread_subscribe",
  "thread_unsubscribe",
  "catalog",
  "agents",
  "diff",
  "rewind_points",
  "skills",
  "commands",
  "memory",
  "search",
  "export",
  "usage_history",
  "importable",
  "mcp_servers",
  "mark_read",
  "terminals",
  "terminal_attach",
  "terminal_detach",
  "browser_tabs",
  "browser_attach",
  "browser_detach",
  "browser_ack",
  "browser_servers",
  "browser_status",
  "accounts_elsewhere",
  "project_origin",
  "speech_models",
  "cloud_speech_models",
  "provider_versions",
  "secrets",
  "octet_update_check",
  "computer_status",
  "computer_windows",
  "computer_state",
  "computer_follow",
  "computer_unfollow",
  "computer_frame_ack",
]);

const serverAccounts: Account[] = [
  {
    id: "sa1",
    provider: "claude",
    kind: "subscription",
    label: "Server",
    identity: "sam@example.com (max)",
    usage: [],
    exhausted_until: null,
    paused: false,
    created_at: minutesAgo(60 * 24 * 12),
    base_url: null,
  },
  {
    id: "sa2",
    provider: "codex",
    kind: "subscription",
    label: "Server (Codex)",
    identity: "sam@example.com",
    usage: [],
    exhausted_until: null,
    paused: false,
    created_at: minutesAgo(60 * 24 * 11),
    base_url: null,
  },
];
/** Server has two of the programs, so two of the lists of models. */
const serverCatalog = (): ProviderCatalog[] =>
  catalog.filter((entry) => entry.provider === "claude" || entry.provider === "codex");
const serverProfiles: Profile[] = [
  {
    alias: "night-shift",
    rows: [
      { provider: "codex", model: "gpt-6.1-sol", effort: "high" },
      { provider: "claude", model: "sonnet", effort: "medium" },
    ],
    accounts: null,
  },
];
let serverSettings: Settings = {
  failover: false,
  notifications: false,
  keep_awake: true,
  sub_agents: true,
  agent_models: {},
  disabled_skills: [],
  house_rules: true,
  disabled_mcp_servers: [],
  trusted_mcp_projects: [],
  start_with_computer: true,
  stay_on: true,
  voice: { words: [] },
  connect: "everything",
  projects_dir: "/home/sam/projects",
  auto_update: true,
  computer_use: false,
  computer_use_remote: false,
  computer_use_mode: "scoped",
  computer_excluded_apps: [],
  tool_search_api: false,
  claude_tool_search: false,
  mcp_tool_gateway: false,
};

/** What Server remembers for its projects. */
const serverMemories = new Map<string, string>();
const SERVER_BILLING = `${SERVER_HOME}/projects/billing-api`;
const SERVER_SHOP = `${SERVER_HOME}/projects/shop-site`;
const SERVER_OPS = `${SERVER_HOME}/projects/ops-scripts`;

/** Server's threads. Their ids are not this computer's: a thread id is one thread, wherever it runs. */
const serverThreads = new Map<string, ThreadSnapshot>(
  [
    thread("s1", "Nightly dependency updates", SERVER_BILLING, "idle", 60 * 7, { account: "sa1" }),
    thread("s2", "Rebuild the search index", SERVER_SHOP, "idle", 25, { account: "sa1", unread: true }),
    thread("s3", "Compare the two backup scripts", SERVER_OPS, "idle", 60 * 30, {
      account: "sa2",
      target: { provider: "codex", model: "gpt-6.1-sol", effort: "medium" },
    }),
  ].map((entry) => [entry.meta.id, entry]),
);
log(
  "s1",
  { type: "user_message", text: "Update the dependencies that have a patch release and run the tests." },
  { type: "turn_started", target: { provider: "claude", model: "opus", effort: "high" }, account: "sa1" },
  { type: "assistant_message", text: "Four packages had a patch release. I updated them; all 212 tests pass." },
  { type: "turn_completed", stop: "completed" },
);
log(
  "s2",
  { type: "user_message", text: "Rebuild the search index from last night's product export." },
  { type: "turn_started", target: { provider: "claude", model: "opus", effort: "high" }, account: "sa1" },
  { type: "assistant_message", text: "The index is rebuilt: 18,402 products, 37 of them without a picture." },
  { type: "turn_completed", stop: "completed" },
);
log(
  "s3",
  { type: "user_message", text: "Do backup.sh and backup-new.sh save the same folders?" },
  { type: "turn_started", target: { provider: "codex", model: "gpt-6.1-sol", effort: "medium" }, account: "sa2" },
  { type: "assistant_message", text: "Nearly: the new one leaves out `/var/lib/octet`. Everything else is the same." },
  { type: "turn_completed", stop: "completed" },
);

/** Server's folders, as far as the preview knows them: what is inside each. */
const SERVER_FOLDERS = new Map<string, FolderEntry[]>([
  ["/", [{ name: "home" }, { name: "srv" }, { name: "var" }]],
  ["/home", [{ name: "sam" }]],
  [SERVER_HOME, [{ name: "backups" }, { name: "Documents" }, { name: "projects" }]],
  [
    `${SERVER_HOME}/projects`,
    [
      { name: "billing-api", git: true },
      { name: "ops-scripts", git: true },
      { name: "scratch" },
      { name: "shop-site", git: true },
    ],
  ],
  [SERVER_SHOP, [{ name: "public" }, { name: "src" }]],
  [`${SERVER_SHOP}/src`, [{ name: "cart" }, { name: "pages" }]],
  [SERVER_BILLING, [{ name: "src" }, { name: "tests" }]],
  [SERVER_OPS, []],
  ["/srv", [{ name: "www" }]],
]);

/** The folders inside one of Server's folders; its projects folder when none is named. */
function serverFolders(asked: string | null | undefined, map: Map<string, FolderEntry[]> = SERVER_FOLDERS): FolderList {
  const path = asked == null || asked === "" ? `${SERVER_HOME}/projects` : asked.length > 1 ? asked.replace(/\/+$/, "") : asked;
  const up = path === "/" ? null : path.slice(0, path.lastIndexOf("/")) || "/";
  const inside = map.get(path);
  // A folder the preview knows only by name is there, and empty.
  const named = up !== null && (map.get(up) ?? []).some((entry) => `${up === "/" ? "" : up}/${entry.name}` === path);
  if (inside === undefined && !named) throw new Error(`There is no folder ${path} on Server.`);
  return { path, parent: up, roots: ["/"], folders: (inside ?? []).map((entry) => ({ git: false, ...entry })) };
}

// ───────── Two more computers: one that is off, one that is closed ─────────
//
// Opened with `?others` in the address (or `octetMock.others(true)`), the
// Connect has two more computers. "Laptop" is off; Connect keeps a copy of
// its conversations, which can be read and nothing else. "Workshop" is on,
// but set to let no other device in: a line to it reads Connect's copy too.
// (They are not there by default, so that the screens and tests made for
// one other computer stay as they are.)
//
//   octetMock.others(true)            Laptop and Workshop are in the Connect
//   octetMock.laptop("on")            Laptop comes back: its line goes down, then up with Laptop itself
//   octetMock.laptop("off")
//   octetMock.workshop("open")        Workshop lets other devices in again
//   octetMock.workshop("closed")
//   octetMock.workshopWorks()         Workshop's thread says something new (it is on, also while closed)
//   octetMock.oldConnect(true)        Connect is from before the shared set

export const MOCK_LAPTOP = "d_laptop5p2w7v";
export const MOCK_WORKSHOP = "d_workshop3j8q";
const LAPTOP_GARDEN = "C:\\Users\\sam\\Documents\\garden";
const LAPTOP_PICTURE = "C:\\Users\\sam\\Pictures\\garden-plan.png";
const WORKSHOP_CNC = "/home/sam/cnc";
/** What the two can do while their own engine answers. */
const OTHER_CAPABILITIES = ["terminals", "request_ids", "sign_in", "folders", "connect", "shared", "projects", "project_send", "attachments", "adopt"];
/** What Connect said when it is from before the shared set. */
const SHARED_UNKNOWN =
  "Your Connect does not keep what your computers have in common yet. Update Octet on the computer Connect runs on, then try again.";

/** The two computers' threads, as Connect's copy holds them (and as they are on the computers themselves). */
const otherThreads = new Map<string, Map<string, ThreadSnapshot>>([
  [
    MOCK_LAPTOP,
    new Map(
      [
        thread("l1", "Plan the vegetable garden", LAPTOP_GARDEN, "idle", 60 * 30),
        thread("l2", "Draft the spring newsletter", "C:\\Users\\sam\\Documents\\club", "idle", 60 * 52, { unread: true }),
      ].map((entry) => [entry.meta.id, entry]),
    ),
  ],
  [
    MOCK_WORKSHOP,
    new Map(
      [
        thread("w1", "Tune the CNC feed rates", WORKSHOP_CNC, "idle", 60 * 5, {
          target: { provider: "codex", model: "gpt-6.1-sol", effort: "medium" },
          account: "wa1",
        }),
      ].map((entry) => [entry.meta.id, entry]),
    ),
  ],
]);
log(
  "l1",
  {
    type: "user_message",
    text: "Where should the tomatoes go? Here is the plan of the garden.",
    attachments: [{ path: LAPTOP_PICTURE, name: "garden-plan.png", kind: "image" }],
  },
  { type: "turn_started", target: { provider: "claude", model: "opus", effort: "high" }, account: "a1" },
  { type: "assistant_message", text: "Along the south fence: they get the most sun there, and the beans can climb the trellis next to them." },
  { type: "turn_completed", stop: "completed" },
);
log(
  "l2",
  { type: "user_message", text: "Draft the spring newsletter: the plant swap is on 12 April." },
  { type: "turn_started", target: { provider: "claude", model: "opus", effort: "high" }, account: "a1" },
  { type: "assistant_message", text: "Here is a draft. **Spring plant swap** — Saturday 12 April, from ten in the club garden." },
  { type: "turn_completed", stop: "completed" },
);
log(
  "w1",
  { type: "user_message", text: "The aluminium cuts chatter at 1200 mm/min. What should the feed rate be?" },
  { type: "turn_started", target: { provider: "codex", model: "gpt-6.1-sol", effort: "medium" }, account: "wa1" },
  { type: "assistant_message", text: "Try 900 mm/min with the same spindle speed, and a shallower cut of 0.5 mm." },
  { type: "turn_completed", stop: "completed" },
);

/** The subscriptions the user has on the other computers, by id: those not signed in here are "elsewhere". */
const ELSEWHERE: AccountElsewhere[] = [
  { provider: "codex", label: "Server (Codex)", identity: "sam@example.com", account: "sa2", devices: [MOCK_SERVER] },
  { provider: "claude", label: "Laptop", identity: "sam@work.example (team)", account: "la1", devices: [MOCK_LAPTOP] },
];
/** The subscriptions this computer has that Server lacks (until it is signed in to them). */
const SERVER_LACKS: AccountElsewhere[] = [
  { provider: "claude", label: "Work", identity: "sam@work.example (team)", account: "a2", devices: [MOCK_THIS_PC] },
];
const serverMissing = (): AccountElsewhere[] =>
  SERVER_LACKS.filter((entry) => !serverAccounts.some((account) => account.id === entry.account));
/** Laptop's own subscription: the work one, as on this computer. */
const laptopAccounts: Account[] = [
  {
    id: "la1",
    provider: "claude",
    kind: "subscription",
    label: "Laptop",
    identity: "sam@work.example (team)",
    usage: [],
    exhausted_until: null,
    paused: false,
    created_at: minutesAgo(60 * 24 * 30),
    base_url: null,
  },
];
/** Who the pretend sign-in signs in as, by provider. */
const SIGNED_IN_AS: Record<string, string> = { claude: "sam@example.com (max)", codex: "sam@example.com" };

/** What Connect holds of what the computers have in common: one item has a kept version beside it. */
function sampleShared(): SharedOverview {
  return {
    items: [
      { kind: "profile", name: "night-shift", deleted: false, by: "Server", at: minutesAgo(60 * 20) },
      { kind: "skill", name: "plain-words", deleted: false, by: PC_NAME, at: minutesAgo(60 * 3) },
      { kind: "skill", name: "review", deleted: false, by: PC_NAME, at: minutesAgo(30) },
      { kind: "tool_server", name: "github", deleted: false, by: PC_NAME, at: minutesAgo(60 * 26) },
      { kind: "skill", name: "old-deploy", deleted: true, by: "Server", at: minutesAgo(60 * 48) },
    ],
    kept: [
      {
        id: "k1",
        kind: "skill",
        name: "review",
        by: "Laptop",
        at: minutesAgo(45),
        lost_to: PC_NAME,
        lost_to_deletion: false,
        newcomer: false,
      },
    ],
  };
}

/** A copy that only reads says this to everything else. */
function onlyRead(name: string, closed: boolean): string {
  return closed
    ? `${name} is closed to other devices right now. Connect's copy of its conversations can only be read.`
    : `${name} is off. Connect's copy of its conversations can only be read.`;
}

/** What a project folder's name is, from where it is fetched from. */
function projectName(address: string): string {
  const last = address.replace(/[\\/]+$/, "").split(/[\\/:]/).pop() ?? "project";
  return last.replace(/\.git$/, "") || "project";
}

export function mockBackend(): Backend {
  let handlers: Handlers | null = null;
  /** The sign-ins that are under way, each with what ends it well. */
  const signIns = new Map<string, () => void>();
  /** Server's sign-ins under way: each finishes as the person it is given. */
  const serverSignIns = new Map<string, (as: string) => void>();
  /** How often the pretend file dialog was opened. */
  let picked = 0;
  /** What the app's notification said while the window was not in front (`octetMock.attention()`). */
  const attention: string[] = [];
  /** Who hears how far the pretend download of a speech model has come. */
  const downloadHeard = new Set<(progress: VoiceDownload) => void>();
  /** The speech model that is being "downloaded", and whether it was told to stop. */
  let downloading: { id: string; cancelled: boolean } | null = null;
  /** What ends the pretend writing-down early (`voiceStop`). */
  let stopTranscribing: (() => void) | null = null;
  // The preview starts with the computer's own microphone. (Where speech is
  // turned into text is kept, as the app keeps it: it was read before this.)
  try {
    localStorage.removeItem("octet.voice.microphone");
  } catch {
    // A browser that keeps nothing has nothing to forget.
  }
  /** The pretend writing-down: the sentence after a moment, or `Stopped.` when it was given up. */
  const heard = (sentence: string) =>
    new Promise<string>((resolve, reject) => {
      const done = setTimeout(() => {
        stopTranscribing = null;
        resolve(sentence);
      }, 1200);
      stopTranscribing = () => {
        clearTimeout(done);
        stopTranscribing = null;
        reject(new Error("Stopped."));
      };
    });
  const speechModel = (id: string): SpeechModel => {
    const found = speechModels.find((model) => model.id === id);
    if (!found) throw new Error(`Octet does not know a speech model called "${id}".`);
    return found;
  };
  const changeSpeechModel = (id: string, change: Partial<SpeechModel>) => {
    speechModels = speechModels.map((model) => (model.id === id ? { ...model, ...change } : model));
  };
  const tell = (...notes: Notification[]) => setTimeout(() => handlers?.notify(notes), 0);

  // ───────── Octet Connect in the preview (see "a second computer" above) ─────────

  /** As whom this computer has joined; `null` after leaving. */
  // (Playing the phone, this is PC: always in the Connect, whatever the phone does.)
  let joinedAs: ConnectInfo["joined"] =
    ALONE && !PHONE ? null : { address: CONNECT_ADDRESS, name: PC_NAME, device: MOCK_THIS_PC, machine: true };
  let serverIs: "on" | "off" | "unreachable" = "on";
  let connectIs: "up" | "down" | "stopped" = "up";
  /** What this device may do on the other computers. */
  let rights: "everything" | "look" = "everything";
  /** Whether Connect itself runs on this computer. */
  let hubHere = false;
  /** Laptop and Workshop are in the Connect (see "two more computers" above). */
  let othersShown = new URLSearchParams(location.search).has("others") || PHONE;
  let laptopIs: "on" | "off" = "off";
  let workshopIs: "open" | "closed" = "closed";
  /** Connect is from before the shared set. */
  let oldConnect = false;
  let shared = sampleShared();
  /** Files put on the other computers and pictures fetched from them, by `machine|path`. */
  const farPictures = new Map<string, string>();
  /** Clones under way, each with what gives it up. */
  const clones = new Map<string, () => void>();
  let devices: ConnectDevice[] = [
    { id: MOCK_THIS_PC, name: PC_NAME, machine: true, rights: "everything", added: minutesAgo(60 * 24 * 12), last_seen: null, online: true },
    { id: MOCK_SERVER, name: "Server", machine: true, rights: "everything", added: minutesAgo(60 * 24 * 12), last_seen: null, online: true },
    { id: "d_phone2b6n0wt", name: "Sam's phone", machine: false, rights: "everything", added: minutesAgo(60 * 24 * 5), last_seen: minutesAgo(190), online: false },
    { id: "d_tablet9c3r5y", name: "Kitchen tablet", machine: false, rights: "look", added: minutesAgo(60 * 24 * 2), last_seen: null, online: false },
  ];
  /** What the last pairing link was for (`octetMock.paired()` joins with it); `null`: none was made. */
  let pairedLook: boolean | null = null;
  /** New devices have to be let in; Connect is on a public address (and so they always have to be). */
  let approval = false;
  let publicAddress = false;
  const mustBeLetIn = () => approval || publicAddress;
  /** Connect is from before letting devices in: it tells nobody who waits, and answers no ask about it. */
  let oldHub = false;
  /** This computer joined and waits to be let in, with this code. */
  let waitingWith: string | null = null;
  /** This computer waited and was not let in: Connect's sentence, until it joins again. */
  let turnedAway: string | null = null;
  /** The refused tries of the last day. */
  let tries: { day: number; last: string | null; from: string | null } = { day: 0, last: null, from: null };
  /** The devices that wait to be let in, the one that asked first first, as a device that may do everything is told. */
  const asksNow = (): ConnectAsking[] =>
    devices
      .filter((device) => device.waiting != null)
      .sort((a, b) => Date.parse(a.waiting!.since) - Date.parse(b.waiting!.since))
      .map((device) => ({
        device: device.id,
        name: device.name,
        machine: device.machine,
        rights: device.waiting!.rights,
        code: device.waiting!.code,
        since: device.waiting!.since,
        ...(device.waiting!.already_in === true ? { already_in: true } : {}),
      }));
  /** A new device joins with a link: in at once, or waiting to be let in. */
  const newDevice = (name: string, machine: boolean, look: boolean): ConnectDevice => {
    const may = look ? "look" : "everything";
    const now = new Date().toISOString();
    return {
      id: `d_new${Date.now().toString(36)}${Math.floor(Math.random() * 1000)}`,
      name,
      machine,
      rights: may,
      added: now,
      last_seen: null,
      online: true,
      ...(mustBeLetIn() ? { waiting: { code: letInCode(), since: now, rights: may } } : {}),
    };
  };
  /** The device Connect itself runs on: this computer, or else Server. */
  const hubDevice = () => (hubHere ? MOCK_THIS_PC : MOCK_SERVER);
  /** The devices as Connect lists them now. */
  const devicesNow = (): ConnectDevice[] =>
    devices.map((device) => ({
      ...device,
      online: device.id === MOCK_SERVER ? serverIs !== "off" : device.online,
      hub: device.id === hubDevice(),
    }));
  /** Whether Server is (still) one of the devices. */
  const serverKnown = () => devices.some((device) => device.id === MOCK_SERVER);
  const serverUnreachable = "Server cannot be reached right now.";
  const serverOff = "Server is not connected right now.";
  let serverOctetVersion = SERVER_VERSION;
  let localSelfUpdate: OctetUpdateStatus = {
    current: "0.3.0",
    available: new URLSearchParams(location.search).has("update") ? "0.4.0" : null,
    installed: null,
    phase: "idle",
    error: null,
    checked_at: null,
  };
  let serverSelfUpdate: OctetUpdateStatus = {
    current: SERVER_VERSION,
    available: new URLSearchParams(location.search).has("update") ? "0.4.0" : null,
    installed: null,
    phase: "idle",
    error: null,
    checked_at: null,
  };
  let selfUpdateError: string | null = null;
  const connectNow = (): ConnectInfo => {
    if (joinedAs === null) {
      return {
        joined: null,
        state: "none",
        why: null,
        rights: null,
        hub: false,
        machines: [],
        shared: null,
        secrets: null,
        code: null,
        asking: [],
        refused: turnedAway,
      };
    }
    const own = joinedAs;
    const up = connectIs === "up";
    /** Why this window has no line to Connect. */
    const lost = connectIs === "stopped" ? CONNECT_REMOVED : CONNECT_LOST;
    // Waiting to be let in: nothing of the Connect yet, only the code (and how the line is).
    if (waitingWith !== null) {
      return {
        joined: { ...own },
        state: up ? "waiting" : "down",
        why: up ? null : CONNECT_LOST,
        rights: null,
        hub: false,
        machines: [],
        shared: null,
        secrets: null,
        code: waitingWith,
        asking: [],
        refused: null,
      };
    }
    const machines: ConnectInfo["machines"] = [
      {
        id: own.device,
        name: own.name,
        online: true,
        version: "0.3.0",
        capabilities: localCapabilities(),
        last_seen: null,
        here: true,
        reach: "up",
        why: null,
        copy: false,
        closed: false,
        reading: "machine",
      },
    ];
    if (serverKnown()) {
      const on = serverIs !== "off";
      const reached = on && up && serverIs === "on";
      machines.push({
        id: MOCK_SERVER,
        name: "Server",
        online: on,
        version: serverOctetVersion,
        capabilities: serverCapabilities(),
        last_seen: on ? null : minutesAgo(4),
        here: false,
        reach: !on ? "off" : reached ? "up" : "down",
        why: !on || reached ? null : up ? serverUnreachable : lost,
        copy: false,
        closed: false,
        reading: reached ? "machine" : null,
      });
    }
    if (othersShown) {
      const laptopOn = laptopIs === "on";
      machines.push({
        id: MOCK_LAPTOP,
        name: "Laptop",
        online: laptopOn,
        version: SERVER_VERSION,
        capabilities: OTHER_CAPABILITIES,
        last_seen: laptopOn ? null : minutesAgo(60 * 3),
        here: false,
        reach: !laptopOn ? "off" : up ? "up" : "down",
        why: laptopOn && !up ? lost : null,
        copy: true,
        closed: false,
        reading: lineTo(MOCK_LAPTOP),
      });
      machines.push({
        id: MOCK_WORKSHOP,
        name: "Workshop",
        online: true,
        version: SERVER_VERSION,
        capabilities: OTHER_CAPABILITIES,
        last_seen: null,
        here: false,
        reach: up ? "up" : "down",
        why: up ? null : lost,
        copy: true,
        closed: workshopIs === "closed",
        reading: lineTo(MOCK_WORKSHOP),
      });
    }
    return {
      joined: { ...own },
      state: up ? "up" : connectIs === "stopped" ? "stopped" : "down",
      why: up ? null : lost,
      rights,
      hub: hubHere,
      machines,
      // As this computer's own link to Connect says it.
      shared: own.machine
        ? {
            state: "in_step",
            why: null,
            unfit: [{ kind: "skill", name: "video-notes", why: "Its folder is larger than a shared skill may be (1 MB)." }],
            failed: [],
            refused: [],
          }
        : null,
      secrets: own.machine ? "has_key" : null,
      code: null,
      // Told to a device that may do everything, by a Connect that knows letting in.
      asking: up && rights === "everything" && !oldHub ? asksNow() : [],
      // Said by Connect to every device in its welcome, and again when it changes (not by a Connect of before).
      letting_in: up && !oldHub ? { approval: mustBeLetIn(), public: publicAddress } : null,
      refused: null,
    };
  };
  /** What this window's line to one of the other computers reads now; `null`: there is none. */
  const lineTo = (machine: string): "machine" | "copy" | null => {
    if (machine === MOCK_SERVER) return serverReached() ? "machine" : null;
    if (!othersShown || joinedAs === null || waitingWith !== null || connectIs !== "up") return null;
    if (machine === MOCK_LAPTOP) return laptopIs === "on" ? "machine" : "copy";
    if (machine === MOCK_WORKSHOP) return workshopIs === "open" ? "machine" : "copy";
    return null;
  };
  const nameOf = (machine: string) => (machine === MOCK_LAPTOP ? "Laptop" : machine === MOCK_WORKSHOP ? "Workshop" : "Server");
  /** Whether this window has a line to Server's engine right now. */
  const serverReached = () =>
    joinedAs !== null && waitingWith === null && serverKnown() && connectIs === "up" && serverIs === "on";
  const tellConnect = () => {
    const info = connectNow();
    setTimeout(() => handlers?.connect(info), 0);
  };
  /**
   * Go from one state to the next, telling the page what the program would:
   * a machine's `connected` or `disconnected`, then what Connect looks like now.
   */
  const connectChanges = (change: () => void, why: string, whyOf: Record<string, string> = {}) => {
    const ids = [MOCK_SERVER, MOCK_LAPTOP, MOCK_WORKSHOP];
    const before = ids.map(lineTo);
    change();
    const after = ids.map(lineTo);
    ids.forEach((id, at) => {
      const [was, now] = [before[at], after[at]];
      if (was === now) return;
      // A line that reaches something else now goes down, then up again.
      if (was !== null) setTimeout(() => handlers?.remoteDisconnected(id, whyOf[id] ?? why), 0);
      if (now !== null) {
        setTimeout(() => handlers?.remoteConnected(id, id === MOCK_SERVER ? serverOctetVersion : SERVER_VERSION, now === "copy"), 0);
      }
    });
    tellConnect();
  };
  /** This computer waited and is not let in: it is no part of that Connect, and is told why. */
  const turnedAwayWith = (why: string) => {
    if (waitingWith === null) return "This computer is not waiting: octetMock.approval(true), then join.";
    connectChanges(() => {
      waitingWith = null;
      joinedAs = null;
      turnedAway = why;
      devices = devices.filter((device) => device.id !== MOCK_THIS_PC);
    }, CONNECT_LOST);
    return why;
  };
  /** What a request about letting in needs first, as the program says it. */
  const mayDecide = async () => {
    if (joinedAs === null) throw new Error(NOT_JOINED);
    if (waitingWith !== null) throw new Error(NOT_IN_YET);
    if (connectIs === "stopped") throw new Error(CONNECT_REMOVED);
    if (connectIs === "down") throw new Error("Not connected to Connect right now.");
    if (rights === "look") throw new Error(LOOK_ONLY);
    // (The window waits for an answer a while; here a little.)
    if (oldHub) {
      await pause(1500);
      throw new Error(NO_ANSWER);
    }
  };
  // The switches for the browser's console.
  (globalThis as { octetMock?: unknown }).octetMock = {
    server: (to: "on" | "off" | "unreachable") => {
      if (to !== "on" && to !== "off" && to !== "unreachable") return 'Say "on", "off" or "unreachable".';
      connectChanges(() => (serverIs = to), to === "off" ? serverOff : serverUnreachable);
      return `Server is ${to}.`;
    },
    connect: (to: "up" | "down" | "stopped") => {
      if (to !== "up" && to !== "down" && to !== "stopped") return 'Say "up", "down" or "stopped".';
      connectChanges(() => (connectIs = to), to === "stopped" ? CONNECT_REMOVED : CONNECT_LOST);
      return `Connect is ${to}.`;
    },
    rights: (to: "everything" | "look") => {
      if (to !== "everything" && to !== "look") return 'Say "everything" or "look".';
      rights = to;
      tellConnect();
      return to === "look" ? "This device may only look at the other computers." : "This device may do everything.";
    },
    hub: (here: boolean) => {
      hubHere = here === true;
      tellConnect();
      return hubHere ? "Connect runs on this computer." : "Connect runs on another computer.";
    },
    others: (shown: boolean) => {
      connectChanges(() => (othersShown = shown === true), NOT_PART);
      return othersShown ? "Laptop (off) and Workshop (closed) are in the Connect." : "Only Server is.";
    },
    laptop: (to: "on" | "off") => {
      if (to !== "on" && to !== "off") return 'Say "on" or "off".';
      const why = to === "on" ? "Laptop is on again." : "Laptop is not connected right now.";
      connectChanges(() => (laptopIs = to), why);
      return `Laptop is ${to}.`;
    },
    selfUpdate: (target: "local" | "server", patch: Partial<OctetUpdateStatus>) => {
      if (target === "local") {
        localSelfUpdate = { ...localSelfUpdate, ...patch };
        tell({ octet_update: { ...localSelfUpdate } });
        return localSelfUpdate;
      }
      serverSelfUpdate = { ...serverSelfUpdate, ...patch };
      if (patch.current) {
        serverOctetVersion = patch.current;
        tellConnect();
      }
      serverTell({ octet_update: { ...serverSelfUpdate } });
      return serverSelfUpdate;
    },
    selfUpdateFails: (reason: string | null) => {
      selfUpdateError = reason;
      return reason ? `Next Octet self-update fails: ${reason}` : "Octet self-updates succeed.";
    },
    workshop: (to: "open" | "closed") => {
      if (to !== "open" && to !== "closed") return 'Say "open" or "closed".';
      const why = to === "open" ? "Workshop is open to other devices again." : "Workshop is closed to other devices right now.";
      connectChanges(() => (workshopIs = to), why);
      return `Workshop is ${to}.`;
    },
    // A new device joins with the last pairing link (as the phone in front of the code would).
    paired: (name = "Sam's new phone") => {
      if (pairedLook === null) return "No pairing link was made: Settings → Connect → Add a device first.";
      const look = pairedLook;
      pairedLook = null;
      const come = newDevice(name, false, look);
      devices = [...devices, come];
      if (come.waiting != null) {
        tellConnect();
        return `${name} joined with the link, and waits to be let in (its code: ${come.waiting.code}).`;
      }
      return `${name} joined with the link.`;
    },
    approval: (on: boolean) => {
      if (on !== true && publicAddress) return "Connect is on a public address, so new devices always have to be let in.";
      approval = on === true;
      // (Connect tells every device when it changes.)
      tellConnect();
      return approval ? "New devices have to be let in." : "New devices are in as soon as they use their link.";
    },
    public: (on: boolean) => {
      publicAddress = on === true;
      if (publicAddress) approval = true;
      tellConnect();
      return publicAddress ? "Connect is on a public address." : "Connect is not on a public address.";
    },
    // This computer waits to be let in (joined while `approval` is on): what happens next.
    letMeIn: () => {
      if (waitingWith === null) return "This computer is not waiting: octetMock.approval(true), then join.";
      connectChanges(() => {
        waitingWith = null;
        devices = devices.map((device) => (device.id === MOCK_THIS_PC ? { ...device, waiting: null } : device));
      }, CONNECT_LOST);
      return "This computer was let in.";
    },
    refuseMe: () => turnedAwayWith(NOT_LET_IN),
    tooLate: () => turnedAwayWith(LET_IN_TOO_LATE),
    // Another device asks to come in while this window is open.
    asks: (how: "everything" | "look" | "raise" = "everything", name?: string) => {
      if (how === "raise") {
        const who = name ?? "Kitchen tablet";
        const there = devices.find((device) => device.name === who && device.rights === "look" && device.waiting == null);
        if (there === undefined) return `${who} is not a device that may only look.`;
        const waiting = { code: letInCode(), since: new Date().toISOString(), rights: "everything" as const, already_in: true };
        devices = devices.map((device) => (device.id === there.id ? { ...device, waiting } : device));
        tellConnect();
        return `${who} asks to be let do everything (its code: ${waiting.code}).`;
      }
      const look = how === "look";
      const come = newDevice(name ?? (look ? "Living-room tablet" : "Sam's laptop"), !look, look);
      const waiting = come.waiting ?? { code: letInCode(), since: come.added, rights: come.rights };
      devices = [...devices, { ...come, waiting }];
      tellConnect();
      return `${come.name} asks to come in (its code: ${waiting.code}).`;
    },
    askGone: (name?: string) => {
      const asks = asksNow();
      const gone = name === undefined ? asks[0] : asks.find((one) => one.name === name);
      if (gone === undefined) return "Nobody is asking to come in.";
      devices = gone.already_in
        ? devices.map((device) => (device.id === gone.device ? { ...device, waiting: null } : device))
        : devices.filter((device) => device.id !== gone.device);
      tellConnect();
      return `${gone.name} does not ask any more.`;
    },
    tries: (day: number, from = "203.0.113.9") => {
      if (!(day >= 0)) return "Say how many.";
      tries = day === 0 ? { day: 0, last: null, from: null } : { day, last: minutesAgo(3), from };
      return day === 0 ? "No tries were refused in the last day." : `${day} tries were refused in the last day.`;
    },
    oldHub: (old: boolean) => {
      oldHub = old === true;
      tellConnect();
      return oldHub ? "Connect is from before letting devices in." : "Connect knows letting devices in.";
    },
    attention: () => (attention.length === 0 ? "No notification was shown." : attention.join("\n")),
    oldConnect: (old: boolean) => {
      oldConnect = old === true;
      return oldConnect ? "Connect is from before the shared set." : "Connect keeps the shared set.";
    },
    // Workshop is on while it is closed, and its thread goes on working: what
    // it says reaches the windows that read Connect's copy of it.
    workshopWorks: (text = "The test cut at 900 mm/min was clean: no chatter.") => {
      if (!othersShown) return "Workshop is not in the Connect: octetMock.others(true) first.";
      const said = log("w1", { type: "assistant_message", text });
      setTimeout(() => {
        if (lineTo(MOCK_WORKSHOP) !== null) {
          handlers?.remoteNotify(MOCK_WORKSHOP, said.map((event) => ({ event: { thread: "w1", event } })));
        }
      }, 0);
      return "Workshop's thread said something.";
    },
  };

  /** A pretend `git clone`: answered at once, its progress said by `say`, then its end. */
  const pretendClone = (say: (...notes: Notification[]) => void, projects: string, separator: string, asked: { address: string; branch?: string | null; into?: string | null }): Response => {
    const address = asked.address.trim();
    if (address === "") throw new Error("Say which project to fetch: its address.");
    const id = `clone-${Date.now()}`;
    const path = asked.into?.trim() || `${projects}${separator}${projectName(address)}`;
    const lines = [
      `Cloning into '${projectName(address)}'...`,
      "Receiving objects:  38% (130/342)",
      "Receiving objects: 100% (342/342), 1.20 MiB | 4.00 MiB/s, done.",
      "Resolving deltas: 100% (198/198), done.",
    ];
    let given = false;
    clones.set(id, () => {
      given = true;
      say({ project_clone_done: { id, error: "The clone was given up, and the folder it had begun is removed." } });
    });
    lines.forEach((text, at) =>
      setTimeout(() => {
        if (!given) say({ project_clone_said: { id, text } });
      }, 300 * (at + 1)),
    );
    setTimeout(() => {
      if (given) return;
      clones.delete(id);
      say({
        project_clone_done: address.includes("private")
          ? { id, error: "git could not fetch it: the address wants a sign-in this computer does not have." }
          : { id, path },
      });
    }, 300 * (lines.length + 1));
    return { project_clone: { id, path } };
  };
  const cloneCancel = (id: string): Response => {
    const give = clones.get(id);
    if (give === undefined) throw new Error("That clone is not under way any more.");
    clones.delete(id);
    give();
    return "ok";
  };
  /** Where a project came from, for the sample projects. */
  const originOf = (cwd: string): Origin => {
    if (cwd === SHOP) return { address: "https://github.com/sam/shop-site.git", branch: "main", unpushed: false, changes: true, root: SHOP, setup: "npm ci" };
    if (cwd === API) return { address: "git@github.com:sam/billing-api.git", branch: "fix/invoices", unpushed: true, changes: false, root: API };
    if (cwd.startsWith(`${SERVER_HOME}/projects/`)) {
      return { address: `https://github.com/sam/${projectName(cwd)}.git`, branch: "main", unpushed: false, changes: false, root: cwd };
    }
    return { address: null, branch: null, unpushed: false, changes: false };
  };

  /** Laptop or Workshop: answered by Connect's copy (reading only), or by the computer itself. */
  const otherRequest = async (machine: string, req: Request): Promise<Response> => {
    const name = nameOf(machine);
    const pool = otherThreads.get(machine)!;
    const reading = lineTo(machine);
    if (reading === null) throw new Error(`${name} cannot be reached right now.`);
    if (typeof req !== "string") {
      if ("thread_list" in req) return { threads: [...pool.values()] };
      if ("thread_subscribe" in req) {
        const found = pool.get(req.thread_subscribe.thread);
        if (!found) throw new Error(`There is no such thread on ${name}.`);
        return { subscribed: { thread: found, events: (events.get(found.meta.id) ?? []).filter((event) => (event.seq ?? 0) >= req.thread_subscribe.from_seq) } };
      }
      if ("thread_unsubscribe" in req || "mark_read" in req) return "ok";
      if ("search" in req) return { search_hits: searchAll(req.search.query, false, pool.values()) };
    }
    // Everything else: the copy only reads.
    if (reading === "copy") throw new Error(onlyRead(name, machine === MOCK_WORKSHOP));
    if (req === "account_list") return { accounts: machine === MOCK_LAPTOP ? laptopAccounts : [] };
    if (req === "profile_list") return { profiles: [] };
    if (req === "settings") return { settings: { ...serverSettings, projects_dir: null } };
    if (req === "defaults") {
      return { defaults: { target: { provider: "claude", model: "opus", effort: "high" }, account: null, permission: "ask", profile: null, isolation: "auto" } };
    }
    if (typeof req === "string") throw new Error(`The pretend ${name} of the preview does not do that.`);
    if ("catalog" in req) return { catalog: serverCatalog() };
    if ("skills" in req) return { skills: [] };
    if ("commands" in req) return { commands: [] };
    if ("agents" in req) return { agents: [] };
    if ("mcp_servers" in req) return { mcp_servers: [] };
    if ("rewind_points" in req) return { rewind_points: [] };
    if ("accounts_elsewhere" in req) return { accounts_elsewhere: [] };
    if ("usage_history" in req) {
      // Laptop is signed in to the work subscription, as this computer is; Workshop to nothing of this computer's.
      return { usage_history: usageThere(req.usage_history.days ?? 30, 0.3, machine === MOCK_LAPTOP ? { a2: "la1" } : {}) };
    }
    if ("send" in req) {
      const { thread: id, text } = req.send;
      if (!pool.has(id)) throw new Error(`There is no such thread on ${name}.`);
      log(id, { type: "user_message", text }, { type: "assistant_message", text: `Done, on ${name}.` });
      return "ok";
    }
    throw new Error(`The pretend ${name} of the preview does not do that.`);
  };

  // What Server says while this window has no line to it is not heard: it is
  // caught up on when the line is back, by following the thread again.
  const serverTell = (...notes: Notification[]) =>
    setTimeout(() => {
      if (serverReached()) handlers?.remoteNotify(MOCK_SERVER, notes);
    }, 0);
  // Server's own secrets (`secrets`): locked, and a passphrase required there.
  let serverSecrets: SecretInfo[] = SERVER_SECRETS_START.map((secret) => ({ ...secret }));
  let serverSecretsOpen = false;
  /** Whether this window asked Server for its secrets (it is then told of changes). */
  let serverSecretsAsked = false;
  const serverSecretsListed = (): SecretList => ({
    secrets: serverSecrets.map((secret) => ({ ...secret })),
    lock: serverSecretsOpen ? "open" : "locked",
    lock_required: true,
  });
  const tellServerSecrets = () => {
    if (serverSecretsAsked) serverTell({ secrets: serverSecretsListed() });
  };
  const serverSecretNamed = (name: string) => {
    const found = serverSecrets.find((secret) => secret.name === name);
    if (found === undefined) throw new Error(SECRET_NO_SUCH);
    return found;
  };
  /** Server's answers about its secrets (`null`: not one of those requests). */
  const serverSecretRequest = async (req: Request): Promise<Response | null> => {
    if (typeof req === "string") return null;
    if ("secrets" in req) {
      serverSecretsAsked = true;
      await pause(120);
      return { secrets: serverSecretsListed() };
    }
    if ("secret_change" in req) {
      const { name, note, rule } = req.secret_change;
      const secret = serverSecretNamed(name);
      if (note !== undefined) {
        if (/[\r\n]/.test(note.trim())) throw new Error("A secret's note is one line.");
        if ([...note.trim()].length > 300) throw new Error("A secret's note can be at most 300 characters.");
      }
      // Server's secrets always have a passphrase: loosening goes by `secret_ask_once`, typed on Server.
      if (rule === "thread" && secret.rule === "ask") throw new Error(SECRET_ASK_ONCE_NEEDS);
      await pause(120);
      serverSecrets = serverSecrets.map((kept) =>
        kept === secret ? { ...kept, ...(note !== undefined ? { note: note.trim() } : {}), ...(rule !== undefined ? { rule } : {}) } : kept,
      );
      tellServerSecrets();
      return { secrets: serverSecretsListed() };
    }
    if ("secret_remove" in req) {
      const secret = serverSecretNamed(req.secret_remove.name);
      await pause(150);
      serverSecrets = serverSecrets.filter((kept) => kept !== secret);
      tellServerSecrets();
      return { secrets: serverSecretsListed() };
    }
    if ("secret_lock" in req) {
      if (serverSecretsOpen) {
        serverSecretsOpen = false;
        tellServerSecrets();
      }
      return { secrets: serverSecretsListed() };
    }
    if ("secret_add" in req || "secret_set" in req || "secret_unlock" in req || "secret_passphrase" in req || "secret_ask_once" in req) {
      throw new Error(SERVER_SECRET_HERE_ONLY);
    }
    return null;
  };
  const serverEmit = (threadId: string, ...kinds: EventKind[]) =>
    serverTell(...log(threadId, ...kinds).map((event) => ({ event: { thread: threadId, event } })));
  const serverUpdate = (threadId: string, change: (snapshot: ThreadSnapshot) => void): ThreadSnapshot => {
    const now = serverThreads.get(threadId);
    if (!now) throw new Error("There is no such thread on Server.");
    const snapshot = structuredClone(now);
    change(snapshot);
    snapshot.meta.updated_at = new Date().toISOString();
    serverThreads.set(threadId, snapshot);
    serverTell({ thread: snapshot });
    return snapshot;
  };
  // Each thread's browser (`mockbrowser.ts`): Server's threads' are said by Server.
  const browsing = pretendBrowsers({
    tellFor: (threadId) => (serverThreads.has(threadId) ? serverTell : tell),
    tellAt: (place) => (place === "server" ? serverTell : tell),
    placeOf: (threadId) => (serverThreads.has(threadId) ? "server" : "here"),
    exists: (threadId) => threads.has(threadId) || serverThreads.has(threadId),
    pause,
    projectOf: (threadId) => (threads.get(threadId) ?? serverThreads.get(threadId))?.meta.project_dir ?? null,
    archived: (threadId) => (threads.get(threadId) ?? serverThreads.get(threadId))?.meta.archived === true,
    threads: () => [...threads.keys(), ...serverThreads.keys()],
    // Stop, hard reload, zoom, find and the picture: this computer's engine (Server's is from before them).
    more: (place) => place === "here" && capable("browser_more"),
  });
  // The AI has a page open in the dark-theme thread (two tabs) and in one of Server's.
  browsing.seed("t3", ["http://localhost:3000/", "http://localhost:3000/still"]);
  browsing.seed("s2", ["http://localhost:8080/still"]);
  // The servers the threads' programs run: the shop's, and one of Server's.
  browsing.serve("t1", [{ port: 5173, program: "node", since: minutesAgo(12) }]);
  browsing.serve("t3", [
    { port: 3000, program: "node", since: minutesAgo(40) },
    { port: 9229, program: "node", since: minutesAgo(40) },
  ]);
  browsing.serve("s2", [{ port: 8080, program: "python3", since: minutesAgo(90) }]);
  Object.assign((globalThis as unknown as { octetMock: Record<string, unknown> }).octetMock, browsing.switches);

  // Stateful pretend Computer Use for this computer ("here") and Server ("server").
  const SAMPLE_COMPUTER_PNG =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
  const COMPUTER_DISABLED =
    "Computer Use is switched off on this computer. Turn it on in Settings → Computer Use.";
  const COMPUTER_REMOTE_OFF =
    "Remote Computer Use control is switched off on this computer. Turn it on in Settings → Computer Use.";
  const COMPUTER_TAKE_OVER_FIRST = "Take over Computer Use first.";

  type ComputerPlace = "here" | "server";
  interface MockComputerLock {
    thread: string;
    holder: ComputerHolder;
    window: ComputerWindow | null;
    paused_reason: string | null;
    last_action: string | null;
  }
  interface MockComputerFollower {
    window: string | null;
    width: number;
    height: number;
    sent: number | null;
    timer: ReturnType<typeof setTimeout> | null;
  }
  interface MockComputerMachine {
    os: string;
    backends: string[];
    windows: ComputerWindow[];
    approved: Map<string, string[]>;
    lock: MockComputerLock | null;
    followers: Map<string, MockComputerFollower>;
    nextSeq: number;
    sandbox: { active: boolean; backend: string | null; display: string | null; note: string };
  }

  const computerMachines: Record<ComputerPlace, MockComputerMachine> = {
    here: {
      os: "windows",
      backends: ["virtual_desktop", "windows_sandbox", "docker_desktop"],
      windows: [
        {
          id: "w-notepad",
          app: "Notepad",
          exe: "notepad.exe",
          title: "notes.txt - Notepad",
          pid: 4120,
          bounds: { x: 120, y: 80, width: 800, height: 600 },
          focused: true,
          minimized: false,
          virtual_desktop: false,
          approved: false,
          sentinel: null,
        },
        {
          id: "w-calc",
          app: "Calculator",
          exe: "CalculatorApp.exe",
          title: "Calculator",
          pid: 4380,
          bounds: { x: 960, y: 120, width: 360, height: 520 },
          focused: false,
          minimized: false,
          virtual_desktop: false,
          approved: false,
          sentinel: null,
        },
        {
          id: "w-vdesk",
          app: "Figma",
          exe: "Figma.exe",
          title: "Checkout mockup - Figma",
          pid: 5110,
          bounds: { x: 0, y: 0, width: 1280, height: 800 },
          focused: false,
          minimized: false,
          virtual_desktop: true,
          approved: false,
          sentinel: null,
        },
      ],
      approved: new Map<string, string[]>([
        ["t1", ["Notepad"]],
        ["t3", ["Notepad", "Calculator"]],
      ]),
      lock: null,
      followers: new Map(),
      nextSeq: 0,
      sandbox: { active: false, backend: null, display: null, note: "" },
    },
    server: {
      os: "linux",
      backends: ["virtual_desktop", "docker_desktop"],
      windows: [
        {
          id: "sw-editor",
          app: "Text Editor",
          exe: "gedit",
          title: "config.yml - Text Editor",
          pid: 2104,
          bounds: { x: 80, y: 60, width: 900, height: 640 },
          focused: true,
          minimized: false,
          virtual_desktop: false,
          approved: false,
          sentinel: null,
        },
      ],
      approved: new Map<string, string[]>([["s2", ["Text Editor"]]]),
      lock: null,
      followers: new Map(),
      nextSeq: 0,
      sandbox: { active: false, backend: null, display: null, note: "" },
    },
  };

  const computerSettingsOf = (place: ComputerPlace) => (place === "server" ? serverSettings : settings);
  const computerThreadsOf = (place: ComputerPlace) => (place === "server" ? serverThreads : threads);
  const computerTell = (place: ComputerPlace, ...notes: Notification[]) =>
    place === "server" ? serverTell(...notes) : tell(...notes);

  const computerStatusOf = (place: ComputerPlace): ComputerStatus => {
    const m = computerMachines[place];
    const s = computerSettingsOf(place);
    return {
      enabled: Boolean(s.computer_use),
      remote_allowed: Boolean(s.computer_use_remote),
      mode: s.computer_use_mode ?? "scoped",
      os: m.os,
      accessibility_ready: true,
      screen_capture_ready: true,
      input_ready: true,
      virtual_desktop_ready: true,
      sandbox_backends: [...m.backends],
      missing_tools: [],
      permissions_hint: null,
      active_thread: m.lock?.thread ?? null,
      active_app: m.lock?.window?.app ?? null,
      sandbox_active: m.sandbox.active,
      sandbox_backend: m.sandbox.backend,
      sandbox_display: m.sandbox.display,
      sandbox_note: m.sandbox.note,
    };
  };

  const computerStateFor = (place: ComputerPlace, threadId: string): ComputerState => {
    const m = computerMachines[place];
    const s = computerSettingsOf(place);
    const approved = [...(m.approved.get(threadId) ?? [])];
    const lock = m.lock;
    const ownerTitle = lock ? (computerThreadsOf(place).get(lock.thread)?.meta.title ?? null) : null;
    const owns = lock !== null && lock.thread === threadId;
    return {
      enabled: Boolean(s.computer_use),
      mode: s.computer_use_mode ?? "scoped",
      holder: owns ? lock.holder : "idle",
      active_window: owns ? lock.window : null,
      approved_apps: approved,
      lock_owner: lock?.thread ?? null,
      lock_owner_title: ownerTitle,
      last_action: owns ? lock.last_action : null,
      paused_reason: owns ? lock.paused_reason : null,
      sandbox_active: m.sandbox.active,
      sandbox_backend: m.sandbox.backend,
      sandbox_display: m.sandbox.display,
      note: m.sandbox.note !== "" ? m.sandbox.note : null,
    };
  };

  const scheduleComputerFrame = (place: ComputerPlace, threadId: string): void => {
    const m = computerMachines[place];
    if (!computerSettingsOf(place).computer_use) return;
    const follower = m.followers.get(threadId);
    if (!follower || follower.sent !== null) return;
    if (follower.timer !== null) clearTimeout(follower.timer);
    follower.timer = setTimeout(() => {
      follower.timer = null;
      if (!m.followers.has(threadId) || !computerSettingsOf(place).computer_use) return;
      if (follower.sent !== null) return;
      const winId = follower.window ?? m.lock?.window?.id ?? m.windows[0]?.id ?? "w-default";
      const seq = ++m.nextSeq;
      follower.sent = seq;
      computerTell(place, {
        computer_frame: {
          thread: threadId,
          seq,
          width: Math.min(Math.max(128, follower.width), 2560),
          height: Math.min(Math.max(128, follower.height), 2560),
          window: winId,
          mime: "image/png",
          data: SAMPLE_COMPUTER_PNG,
        },
      });
    }, 15);
  };

  const broadcastComputerStates = (place: ComputerPlace): void => {
    const m = computerMachines[place];
    const ids = new Set<string>(m.followers.keys());
    if (m.lock) ids.add(m.lock.thread);
    for (const tid of ids) {
      if (computerThreadsOf(place).has(tid)) {
        computerTell(place, { computer_state: { thread: tid, state: computerStateFor(place, tid) } });
      }
    }
  };

  const computerSettingsChanged = (place: ComputerPlace): void => {
    const m = computerMachines[place];
    const enabled = Boolean(computerSettingsOf(place).computer_use);
    if (!enabled && m.lock !== null) {
      const prev = m.lock.thread;
      m.lock = null;
      computerTell(place, { computer_state: { thread: prev, state: computerStateFor(place, prev) } });
      computerTell(place, { computer_alert: { active: false, thread: null, app: null, message: null } });
    }
    broadcastComputerStates(place);
    if (enabled) {
      for (const tid of m.followers.keys()) scheduleComputerFrame(place, tid);
    }
  };

  const handleComputerRequest = (req: Request, place: ComputerPlace): Response | null => {
    if (typeof req === "string") return null;
    const key = Object.keys(req)[0] ?? "";
    if (!key.startsWith("computer_")) return null;
    const hasCap = place === "server" ? serverCapabilities().includes("computer_use") : capable("computer_use");
    if (!hasCap) throw new Error(`unknown variant \`${key}\``);

    const m = computerMachines[place];
    const s = computerSettingsOf(place);
    const map = computerThreadsOf(place);

    if ("computer_status" in req) {
      return { computer_status: computerStatusOf(place) };
    }
    if ("computer_windows" in req) {
      const tid = req.computer_windows.thread ?? null;
      if (tid !== null && !map.has(tid)) throw new Error("There is no such thread.");
      const includeVirtual = req.computer_windows.include_virtual === true;
      const excluded = new Set((s.computer_excluded_apps ?? []).map((entry) => entry.trim().toLowerCase()).filter(Boolean));
      const approvedSet = new Set((tid ? (m.approved.get(tid) ?? []) : []).map((entry) => entry.toLowerCase()));
      const windows = m.windows
        .filter((w) => includeVirtual || !w.virtual_desktop)
        .filter((w) => !excluded.has(w.app.toLowerCase()) && !excluded.has(w.exe.toLowerCase()))
        .map((w) => ({ ...w, approved: approvedSet.has(w.app.toLowerCase()) }));
      return { computer_windows: { windows } };
    }
    if ("computer_state" in req) {
      const tid = req.computer_state.thread;
      if (!map.has(tid)) throw new Error("There is no such thread.");
      return { computer_state: computerStateFor(place, tid) };
    }
    if ("computer_follow" in req) {
      const { thread: tid, window, width, height } = req.computer_follow;
      if (!map.has(tid)) throw new Error("There is no such thread.");
      const prev = m.followers.get(tid);
      if (prev?.timer) clearTimeout(prev.timer);
      m.followers.set(tid, {
        window: window?.trim() || null,
        width: Math.max(128, Math.round(width)),
        height: Math.max(128, Math.round(height)),
        sent: null,
        timer: null,
      });
      scheduleComputerFrame(place, tid);
      return { computer_state: computerStateFor(place, tid) };
    }
    if ("computer_unfollow" in req) {
      const tid = req.computer_unfollow.thread;
      const prev = m.followers.get(tid);
      if (prev?.timer) clearTimeout(prev.timer);
      m.followers.delete(tid);
      return "ok";
    }
    if ("computer_frame_ack" in req) {
      const { thread: tid, seq } = req.computer_frame_ack;
      const follower = m.followers.get(tid);
      if (follower && follower.sent === seq) {
        follower.sent = null;
        scheduleComputerFrame(place, tid);
      }
      return "ok";
    }
    if ("computer_control" in req) {
      const { thread: tid, control } = req.computer_control;
      if (!map.has(tid)) throw new Error("There is no such thread.");
      if (
        place === "server" &&
        !s.computer_use_remote &&
        control.action !== "pause" &&
        control.action !== "emergency_stop"
      ) {
        throw new Error(COMPUTER_REMOTE_OFF);
      }
      switch (control.action) {
        case "take_over": {
          if (!s.computer_use) throw new Error(COMPUTER_DISABLED);
          if (m.lock && m.lock.thread !== tid) {
            throw new Error(`Another thread (${m.lock.thread}) currently holds Computer Use control.`);
          }
          m.lock = {
            thread: tid,
            holder: "user",
            window: m.lock?.window ?? m.windows[0] ?? null,
            paused_reason: null,
            last_action: m.lock?.last_action ?? null,
          };
          computerTell(place, { computer_state: { thread: tid, state: computerStateFor(place, tid) } });
          computerTell(place, { computer_alert: { active: false, thread: null, app: null, message: null } });
          break;
        }
        case "hand_back": {
          if (m.lock && m.lock.thread !== tid) {
            throw new Error(`Another thread (${m.lock.thread}) currently holds Computer Use control.`);
          }
          const snap = map.get(tid);
          const busy = snap?.meta.status === "running" || snap?.meta.status === "waiting_approval";
          if (m.lock) {
            if (busy) {
              m.lock = { ...m.lock, holder: "ai", paused_reason: null };
              computerTell(place, { computer_state: { thread: tid, state: computerStateFor(place, tid) } });
              computerTell(place, {
                computer_alert: {
                  active: true,
                  thread: tid,
                  app: m.lock.window?.app ?? null,
                  message: m.lock.window ? `AI is controlling ${m.lock.window.app}` : "AI is controlling a desktop app",
                },
              });
            } else {
              m.lock = null;
              computerTell(place, { computer_state: { thread: tid, state: computerStateFor(place, tid) } });
              computerTell(place, { computer_alert: { active: false, thread: null, app: null, message: null } });
            }
          } else {
            computerTell(place, { computer_state: { thread: tid, state: computerStateFor(place, tid) } });
          }
          break;
        }
        case "pause": {
          if (m.lock && m.lock.thread !== tid) {
            throw new Error(`Another thread (${m.lock.thread}) currently holds Computer Use control.`);
          }
          const reason = "Paused by user.";
          m.lock = {
            thread: tid,
            holder: "paused",
            window: m.lock?.window ?? null,
            paused_reason: reason,
            last_action: m.lock?.last_action ?? null,
          };
          computerTell(place, { computer_state: { thread: tid, state: computerStateFor(place, tid) } });
          computerTell(place, {
            computer_alert: { active: false, thread: tid, app: m.lock.window?.app ?? null, message: reason },
          });
          break;
        }
        case "emergency_stop": {
          const prevOwner = m.lock?.thread ?? null;
          m.lock = null;
          if (prevOwner !== null && prevOwner !== tid && map.has(prevOwner)) {
            computerTell(place, { computer_state: { thread: prevOwner, state: computerStateFor(place, prevOwner) } });
          }
          computerTell(place, { computer_state: { thread: tid, state: computerStateFor(place, tid) } });
          computerTell(place, { computer_alert: { active: false, thread: null, app: null, message: null } });
          break;
        }
        case "revoke_app": {
          const target = control.app.trim().toLowerCase();
          const kept = (m.approved.get(tid) ?? []).filter((entry) => entry.toLowerCase() !== target);
          m.approved.set(tid, kept);
          if (m.lock && m.lock.thread === tid && m.lock.holder === "ai" && m.lock.window?.app.toLowerCase() === target) {
            m.lock = null;
            computerTell(place, { computer_alert: { active: false, thread: null, app: null, message: null } });
          }
          computerTell(place, { computer_state: { thread: tid, state: computerStateFor(place, tid) } });
          break;
        }
        case "revoke_all": {
          m.approved.set(tid, []);
          if (m.lock && m.lock.thread === tid && m.lock.holder === "ai") {
            m.lock = null;
            computerTell(place, { computer_alert: { active: false, thread: null, app: null, message: null } });
          }
          computerTell(place, { computer_state: { thread: tid, state: computerStateFor(place, tid) } });
          break;
        }
      }
      return { computer_state: computerStateFor(place, tid) };
    }
    if ("computer_input" in req) {
      const { thread: tid, window } = req.computer_input;
      if (!map.has(tid)) throw new Error("There is no such thread.");
      if (!s.computer_use) throw new Error(COMPUTER_DISABLED);
      if (place === "server" && !s.computer_use_remote) throw new Error(COMPUTER_REMOTE_OFF);
      if (!m.lock || m.lock.thread !== tid || m.lock.holder !== "user") {
        throw new Error(COMPUTER_TAKE_OVER_FIRST);
      }
      if (window.trim() === "") throw new Error("Give a desktop window id for input.");
      return "ok";
    }
    if ("computer_sandbox" in req) {
      const { sandbox } = req.computer_sandbox;
      if (sandbox.action === "status") {
        return { computer_status: computerStatusOf(place) };
      }
      if (!s.computer_use) throw new Error(COMPUTER_DISABLED);
      if (place === "server" && !s.computer_use_remote) throw new Error(COMPUTER_REMOTE_OFF);
      if (sandbox.action === "start") {
        if (!m.backends.includes(sandbox.backend)) {
          throw new Error(
            `Unknown sandbox backend "${sandbox.backend}". Choose ${m.backends.join(", ")}.`,
          );
        }
        const display =
          sandbox.backend === "virtual_desktop"
            ? "OctetDesktop-1"
            : sandbox.backend === "docker_desktop"
              ? ":99"
              : "WindowsSandbox";
        m.sandbox = {
          active: true,
          backend: sandbox.backend,
          display,
          note: `${sandbox.backend} is running.`,
        };
        broadcastComputerStates(place);
        return { computer_status: computerStatusOf(place) };
      }
      m.sandbox = { active: false, backend: null, display: null, note: "" };
      broadcastComputerStates(place);
      return { computer_status: computerStatusOf(place) };
    }
    if ("computer_tool" in req) {
      return { computer_tool: { text: "Mock Computer Use tool completed.", error: false } };
    }
    return null;
  };

  Object.assign((globalThis as unknown as { octetMock: Record<string, unknown> }).octetMock, {
    computerAiActive(threadId: string, app?: string) {
      const place: ComputerPlace = serverThreads.has(threadId) ? "server" : "here";
      const m = computerMachines[place];
      const win =
        (app ? m.windows.find((w) => w.app.toLowerCase() === app.toLowerCase()) : null) ?? m.windows[0] ?? null;
      m.lock = {
        thread: threadId,
        holder: "ai",
        window: win,
        paused_reason: null,
        last_action: win ? `Clicking button in ${win.app}` : "Working in desktop app",
      };
      computerTell(place, { computer_state: { thread: threadId, state: computerStateFor(place, threadId) } });
      computerTell(place, {
        computer_alert: {
          active: true,
          thread: threadId,
          app: win?.app ?? null,
          message: m.lock.last_action,
        },
      });
      return "ok";
    },
    computerServer(enabled: boolean, remoteAllowed: boolean) {
      serverSettings = { ...serverSettings, computer_use: enabled, computer_use_remote: remoteAllowed };
      serverTell({ settings: serverSettings });
      computerSettingsChanged("server");
      return "ok";
    },
  });
  // Server's programs (`provider_install`): Claude Code is there, Codex and Antigravity are not, and can be installed.
  const serverPrograms = new Map<string, ProviderVersion>([
    ["claude", { provider: "claude", installed: "2.1.320", newest: "2.1.400", update: { command: "claude update", kind: "native" }, busy: false }],
    ["codex", { provider: "codex", installed: null, newest: null, update: null, busy: false, install: installWay("codex", false) }],
    ["antigravity", { provider: "antigravity", installed: null, newest: null, update: null, busy: false, install: installWay("antigravity", false) }],
    ["kimi", { provider: "kimi", installed: null, newest: null, update: null, busy: false, page: "https://moonshotai.github.io/kimi-code/en/guides/getting-started.html" }],
  ]);
  const serverInstaller = pretendInstaller(serverPrograms, (...notes) => serverTell(...notes));
  let serverDefaults: Defaults = {
    target: { provider: "claude", model: "opus", effort: "high" },
    account: "sa1",
    permission: "ask",
    profile: null,
    isolation: "auto",
  };
  /** Server's engine: its own threads, accounts, models, profiles and folders. */
  const serverRequest = async (req: Request): Promise<Response> => {
    // A device that may only look is refused everything that changes something, by Server itself.
    const asked = typeof req === "string" ? req : (Object.keys(req)[0] ?? "");
    const reads = typeof req === "string" || LOOKS.has(asked);
    if (rights === "look" && !reads) throw new Error(MAY_ONLY_LOOK);
    if (req === "account_list") return { accounts: serverAccounts };
    if (req === "defaults") {
      return { defaults: { ...serverDefaults } };
    }
    if (req === "profile_list") return { profiles: serverProfiles };
    if (req === "settings") return { settings: serverSettings };
    if (req === "automations") return { automations: [] };
    const aboutSecrets = await serverSecretRequest(req);
    if (aboutSecrets !== null) return aboutSecrets;
    if (typeof req === "string") throw new Error("The pretend Server of the preview does not do that.");
    if ("catalog" in req) return { catalog: serverCatalog() };
    if ("provider_versions" in req) return { provider_versions: { found: [...serverPrograms.values()].map((known) => ({ ...known })) } };
    if ("provider_install" in req) return serverInstaller.install(req.provider_install.provider);
    if ("provider_install_cancel" in req) return serverInstaller.cancel(req.provider_install_cancel.provider);
    if ("provider_update" in req) return serverInstaller.update(req.provider_update.provider);
    if ("octet_update_check" in req) {
      if (!serverCapabilities().includes("self_update")) throw new Error("unknown variant `octet_update_check`");
      if (req.octet_update_check.now && selfUpdateError !== null) throw new Error(selfUpdateError);
      if (req.octet_update_check.now) {
        serverSelfUpdate = { ...serverSelfUpdate, checked_at: new Date().toISOString(), error: null };
        serverTell({ octet_update: { ...serverSelfUpdate } });
      }
      return { octet_update: { ...serverSelfUpdate } };
    }
    if ("octet_update" in req) {
      if (!serverCapabilities().includes("self_update")) throw new Error("unknown variant `octet_update`");
      if (selfUpdateError !== null) throw new Error(selfUpdateError);
      const nextVer = serverSelfUpdate.installed ?? serverSelfUpdate.available;
      if (nextVer === null || nextVer === undefined) {
        serverSelfUpdate = { ...serverSelfUpdate, phase: "idle", error: null, checked_at: new Date().toISOString() };
        serverTell({ octet_update: { ...serverSelfUpdate } });
        return { octet_update: { ...serverSelfUpdate } };
      }
      serverSelfUpdate = {
        ...serverSelfUpdate,
        available: nextVer,
        installed: nextVer,
        phase: "restarting",
        error: null,
        checked_at: new Date().toISOString(),
      };
      serverTell({ octet_update: { ...serverSelfUpdate } });
      setTimeout(() => {
        serverOctetVersion = nextVer;
        serverSelfUpdate = {
          current: nextVer,
          available: null,
          installed: null,
          phase: "idle",
          error: null,
          checked_at: new Date().toISOString(),
        };
        tellConnect();
        serverTell({ octet_update: { ...serverSelfUpdate } });
      }, 150);
      return { octet_update: { ...serverSelfUpdate } };
    }
    if ("thread_list" in req) return { threads: [...serverThreads.values()] };
    if ("pull_requests" in req) {
      const found = [...new Set(req.pull_requests.threads)].filter((id) => serverThreads.has(id));
      return { pull_requests: { found: found.map((id) => ({ thread: id, branch: null, pull_request: null, ...SERVER_GIT[id] })) } };
    }
    if ("pull_request_details" in req) {
      const pr = SERVER_GIT[req.pull_request_details.thread]?.pull_request;
      if (!pr) throw new Error("No pull request found for this thread's branch.");
      return {
        pull_request_details: {
          number: pr.number,
          checks: [
            {
              name: "test-suite",
              state: "FAILURE",
              bucket: "fail",
              link: `https://github.com/octet-demo/project/actions/runs/500123/job/1`,
              workflow: "CI",
              run_id: "500123",
            },
          ],
          comments: [
            {
              id: "mock-c1",
              author: "reviewer",
              body: "Please add a test for the edge case.",
              path: "src/lib.rs",
              line: 42,
              created_at: "2026-12-15T10:00:00Z",
              url: `${pr.url}#discussion_r1`,
            },
          ],
        },
      };
    }
    if ("pull_request_rerun_failed" in req) {
      const ids = [...new Set(req.pull_request_rerun_failed.run_ids)];
      if (ids.length === 0) throw new Error("No failed workflow runs to re-run.");
      return { pull_request_rerun: { count: ids.length } };
    }
    if ("pr_check_log" in req) {
      return {
        pr_check_log: {
          log: `Run #${req.pr_check_log.run_id} failed:\nError: assertion failed at src/lib.rs:42\n`,
          truncated: false,
        },
      };
    }
    if ("folders" in req) {
      await pause(120);
      return { folders: serverFolders(req.folders.path, serverFolderMap) };
    }
    if ("thread_subscribe" in req) {
      const id = req.thread_subscribe.thread;
      if (!serverThreads.has(id)) throw new Error("There is no such thread on Server.");
      const looked = serverThreads.get(id)!.meta.unread === true ? serverUpdate(id, (now) => (now.meta.unread = false)) : serverThreads.get(id)!;
      return {
        subscribed: {
          thread: looked,
          events: (events.get(id) ?? []).filter((event) => (event.seq ?? 0) >= req.thread_subscribe.from_seq),
        },
      };
    }
    if ("thread_unsubscribe" in req) return "ok";
    if ("thread_create" in req) {
      const id = `s${Date.now()}`;
      const where = startedIn(id, req.thread_create.project_dir, `${SERVER_HOME}/.octet/chats`, "/");
      const created = thread(id, req.thread_create.title ?? "New thread", where.project_dir, "idle", 0, {
        target: req.thread_create.target ?? serverDefaults.target,
        account: req.thread_create.account ?? serverDefaults.account,
        permission: req.thread_create.permission ?? serverDefaults.permission,
        profile: req.thread_create.profile ?? serverDefaults.profile,
        isolation: req.thread_create.isolation ?? serverDefaults.isolation ?? "auto",
        ...where,
      });
      if (req.thread_create.permission != null) serverDefaults = { ...serverDefaults, permission: req.thread_create.permission };
      if (!where.no_project && req.thread_create.isolation != null) {
        serverDefaults = { ...serverDefaults, isolation: req.thread_create.isolation };
      }
      if (req.thread_create.profile !== undefined && req.thread_create.profile !== null) {
        serverDefaults = { ...serverDefaults, profile: req.thread_create.profile };
      } else if (req.thread_create.target !== undefined && req.thread_create.target !== null) {
        serverDefaults = { ...serverDefaults, target: req.thread_create.target, profile: null };
      }
      if (req.thread_create.account !== undefined) serverDefaults = { ...serverDefaults, account: req.thread_create.account };
      created.usage = null;
      serverThreads.set(id, created);
      serverTell({ thread: created });
      return { thread: created };
    }
    if ("send" in req) {
      const { thread: id, text } = req.send;
      const before = serverUpdate(id, (now) => {
        if (now.meta.title === "New thread") now.meta.title = text.slice(0, 48);
        now.meta.status = "running";
      });
      serverEmit(id, { type: "user_message", text }, { type: "turn_started", target: before.meta.target, account: before.meta.account });
      // Server "works" for a moment, and goes on doing so when this window is away.
      setTimeout(() => {
        if (serverThreads.get(id)?.meta.status !== "running") return;
        serverEmit(
          id,
          { type: "assistant_message", text: "Done, on Server. This is a **sample answer** from the pretend second computer." },
          { type: "turn_completed", stop: "completed" },
        );
        serverUpdate(id, (now) => (now.meta.status = "idle"));
      }, 900);
      return "ok";
    }
    if ("interrupt" in req) {
      serverEmit(req.interrupt.thread, { type: "turn_completed", stop: "interrupted" });
      serverUpdate(req.interrupt.thread, (now) => (now.meta.status = "idle"));
      return "ok";
    }
    if ("thread_force_stop" in req) {
      serverEmit(req.thread_force_stop.thread, { type: "turn_completed", stop: "interrupted" });
      serverUpdate(req.thread_force_stop.thread, (now) => {
        now.meta.status = "idle";
        now.meta.last_stop = "interrupted";
      });
      return "ok";
    }
    if ("rename" in req) {
      serverUpdate(req.rename.thread, (now) => (now.meta.title = req.rename.title));
      return "ok";
    }
    if ("archive" in req) {
      const id = req.archive.thread;
      serverUpdate(id, (now) => (now.meta.archived = req.archive.archived));
      const snap = serverThreads.get(id);
      if (req.archive.archived) serverThreads.delete(id);
      return snap !== undefined ? { thread: structuredClone(snap) } : "ok";
    }
    if ("pin" in req) {
      serverUpdate(req.pin.thread, (now) => (now.meta.pinned = req.pin.pinned));
      return "ok";
    }
    if ("thread_mute" in req) {
      const { thread: id, muted } = req.thread_mute;
      serverUpdate(id, (now) => (now.meta.muted = muted));
      const snap = serverThreads.get(id);
      return snap !== undefined ? { thread: structuredClone(snap) } : "ok";
    }
    if ("desktop_active" in req) {
      return "ok";
    }
    if ("mark_read" in req) {
      serverUpdate(req.mark_read.thread, (now) => (now.meta.unread = req.mark_read.unread === true));
      return "ok";
    }
    if ("set_target" in req) {
      serverDefaults = { ...serverDefaults, target: req.set_target.target, profile: null };
      serverUpdate(req.set_target.thread, (now) => (now.meta.target = req.set_target.target));
      return "ok";
    }
    if ("set_account" in req) {
      serverDefaults = { ...serverDefaults, account: req.set_account.account };
      serverUpdate(req.set_account.thread, (now) => (now.meta.account = req.set_account.account));
      return "ok";
    }
    if ("set_permission" in req) {
      serverDefaults = { ...serverDefaults, permission: req.set_permission.mode };
      serverUpdate(req.set_permission.thread, (now) => (now.meta.permission = req.set_permission.mode));
      return "ok";
    }
    if ("set_profile" in req) {
      serverDefaults = { ...serverDefaults, profile: req.set_profile.profile };
      serverUpdate(req.set_profile.thread, (now) => (now.meta.profile = req.set_profile.profile));
      return "ok";
    }
    // Nothing was changed by the sample threads there.
    if ("diff" in req) {
      const now = serverThreads.get(req.diff.thread);
      if (!now) throw new Error("There is no such thread on Server.");
      return { diff: { files: [], patch: "", work_dir: now.meta.project_dir, branch: null, base: null, uncommitted: false } };
    }
    if ("export" in req) {
      const now = serverThreads.get(req.export.thread);
      if (!now) throw new Error("There is no such thread on Server.");
      return { text: { text: markdownOf(now) } };
    }
    if ("memory" in req) return { text: { text: serverMemories.get(req.memory.project_dir) ?? "" } };
    if ("set_memory" in req) {
      serverMemories.set(req.set_memory.project_dir, req.set_memory.text);
      return "ok";
    }
    if ("compact" in req) {
      serverEmit(req.compact.thread, {
        type: "compacted",
        summary: "Summarised the earlier conversation to carry on with less context.",
      });
      serverEmit(req.compact.thread, { type: "info", text: COMPACTED_TEXT });
      return "ok";
    }
    if ("clear" in req) {
      serverEmit(req.clear.thread, { type: "cleared" });
      serverEmit(req.clear.thread, { type: "info", text: CLEARED_TEXT });
      return "ok";
    }
    // Nothing waits in the queues there.
    if ("resume_queue" in req) throw new Error("Nothing in this thread's queue is being held back.");
    if ("edit_queued" in req) throw new Error("That message has already been sent, so it can no longer be changed.");
    // Its browsers are pretend ones like this computer's, kept apart by the thread they belong to.
    const viaBrowser = browsing.request(req, "server");
    if (viaBrowser !== null) return viaBrowser;
    const viaComputer = handleComputerRequest(req, "server");
    if (viaComputer !== null) return viaComputer;
    if ("set_settings" in req) {
      serverSettings = req.set_settings.settings;
      serverTell({ settings: serverSettings });
      computerSettingsChanged("server");
      return "ok";
    }
    // Its terminals are pretend shells like this computer's, kept apart by the thread they belong to.
    if ("terminals" in req) {
      return { terminals: [...shells.values()].filter((shell) => shell.far).map((shell) => shell.info) };
    }
    if (
      "terminal_open" in req ||
      "terminal_attach" in req ||
      "terminal_detach" in req ||
      "terminal_input" in req ||
      "terminal_resize" in req ||
      "terminal_close" in req
    ) {
      return request(req);
    }
    // What a thread's screen asks for when it opens: there is none of it on the pretend Server.
    if ("rewind_points" in req) return { rewind_points: [] };
    if ("skills" in req) return { skills: [] };
    if ("commands" in req) return { commands: [] };
    if ("agents" in req) return { agents: [] };
    if ("mcp_servers" in req) return { mcp_servers: [] };
    if ("search" in req) return { search_hits: searchAll(req.search.query, false, serverThreads.values()) };
    if ("usage_history" in req) {
      await pause(200);
      // Server is signed in to the same Claude and ChatGPT subscriptions as this computer.
      return { usage_history: usageThere(req.usage_history.days ?? 30, 0.4, { a1: "sa1", a3: "sa2" }) };
    }
    // What stage 3 added, as Server's engine answers it.
    if ("accounts_elsewhere" in req) return { accounts_elsewhere: serverMissing() };
    // Signing Server in: Server's own pretend provider program. The page
    // shows its address and hands on a code; `good` is taken as the same
    // person as on the other computer, one with `other` in it as somebody
    // else, one without a `#` is asked for again, any other is refused.
    if ("sign_in_start" in req) {
      const { provider } = req.sign_in_start;
      if (provider !== "claude" && provider !== "codex") throw new Error(`Server cannot sign in to ${provider} from here.`);
      const againId = req.sign_in_start.again ?? null;
      const againAccount = againId === null ? undefined : serverAccounts.find((account) => account.id === againId);
      if (againId !== null && againAccount === undefined) throw new Error("There is no such account.");
      const wanted = againId !== null ? null : (req.sign_in_start.account ?? null);
      if (wanted !== null && serverAccounts.some((account) => account.id === wanted)) {
        throw new Error("That subscription is signed in on Server already.");
      }
      const elsewhere = wanted === null ? undefined : SERVER_LACKS.find((entry) => entry.account === wanted);
      await pause(600);
      const id = `server-sign-in-${Date.now()}`;
      const step: SignInStep =
        provider === "claude"
          ? { id, provider, address: "https://claude.example/oauth/authorize?code=true&client_id=preview&state=server", opened: false, wants_code: true }
          : { id, provider, address: "https://openai.example/codex/device", show_code: "QX7P-4LT2K" };
      const finish = (as: string) => {
        if (serverSignIns.delete(id) === false) return;
        if (againAccount !== undefined) {
          const current = serverAccounts.find((entry) => entry.id === againAccount.id) ?? againAccount;
          const { signed_out: _out, usage_check_failed: _failed, ...rest } = current;
          const account: Account = { ...rest };
          const at = serverAccounts.findIndex((entry) => entry.id === account.id);
          if (at >= 0) serverAccounts[at] = account;
          serverTell({ accounts: [...serverAccounts] }, { sign_in_done: { id, provider, account, note: null } });
          return;
        }
        const sameOne = elsewhere !== undefined && elsewhere.identity === as;
        const account: Account = {
          id: sameOne ? elsewhere.account : `sa-${Date.now()}`,
          provider,
          kind: "subscription",
          label: req.sign_in_start.label ?? elsewhere?.label ?? as,
          identity: as,
          usage: [],
          exhausted_until: null,
          paused: false,
          created_at: new Date().toISOString(),
          base_url: null,
        };
        serverAccounts.push(account);
        const note =
          elsewhere !== undefined && !sameOne
            ? `Server signed in as ${as}, not as ${elsewhere.identity} as on ${elsewhere.devices[0] === MOCK_THIS_PC ? (joinedAs?.name ?? MOCK_COMPUTER_NAME) : nameOf(elsewhere.devices[0] ?? MOCK_THIS_PC)}, so it was added there as an account of its own.`
            : null;
        serverTell({ accounts: [...serverAccounts] }, { sign_in_done: { id, provider, account, note } }, { accounts_elsewhere: serverMissing() });
      };
      serverSignIns.set(id, finish);
      return { sign_in: step };
    }
    if ("sign_in_code" in req) {
      const { id, code } = req.sign_in_code;
      const finish = serverSignIns.get(id);
      if (finish === undefined) throw new Error("That sign-in is no longer under way on Server. Start it again.");
      await pause(300);
      if (code === "good") finish(SERVER_LACKS[0]!.identity);
      else if (code.includes("other")) finish("sam@example.com (max)");
      else if (!code.includes("#")) {
        serverTell({ sign_in_said: { id, provider: "claude", text: "That doesn't look like the full code. Copy all of it, including the # in the middle." } });
      } else {
        serverSignIns.delete(id);
        serverTell({ sign_in_done: { id, provider: "claude", error: "Claude Code on Server did not finish signing in. It said: That code wasn't accepted. Sign in again to get a new code." } });
      }
      return "ok";
    }
    if ("sign_in_cancel" in req) {
      serverSignIns.delete(req.sign_in_cancel.id);
      return "ok";
    }
    if ("project_clone" in req) return pretendClone(serverTell, `${SERVER_HOME}/projects`, "/", req.project_clone);
    if ("project_clone_cancel" in req) return cloneCancel(req.project_clone_cancel.id);
    if ("project_origin" in req) return { project_origin: originOf(req.project_origin.cwd) };
    if ("thread_adopt" in req) return adopt(req.thread_adopt, "server");
    throw new Error("The pretend Server of the preview does not do that.");
  };
  /**
   * A conversation read elsewhere, continued as a new thread (`thread_adopt`):
   * on this computer, or on Server.
   */
  const adopt = async (asked: Extract<Request, { thread_adopt: unknown }>["thread_adopt"], on: "here" | "server"): Promise<Response> => {
    if (asked.messages.length === 0) throw new Error("There is nothing to continue: the conversation has no messages.");
    if (asked.messages.length > ADOPT_MESSAGES) throw new Error(`That conversation is too long to continue here (more than ${ADOPT_MESSAGES} messages).`);
    await pause(400);
    const first = asked.messages.find((message) => message.role === "user")?.text ?? "Continued conversation";
    const prefix = on === "server" ? "s" : "t";
    const id = `${prefix}${Date.now()}`;
    const made = thread(id, asked.title?.trim() || first.slice(0, 48), asked.project_dir, "idle", 0, {
      account: on === "server" ? "sa1" : "a1",
    });
    made.usage = null;
    log(
      id,
      ...asked.messages.map((message): EventKind =>
        message.role === "user" ? { type: "user_message", text: message.text } : { type: "assistant_message", text: message.text },
      ),
      { type: "info", text: `Continued from a conversation on ${asked.from} (${asked.messages.length} messages). The next message continues it here.` },
    );
    if (on === "server") {
      serverThreads.set(id, made);
      serverTell({ thread: made });
    } else {
      threads.set(id, made);
      tell({ thread: made });
    }
    return { thread: made };
  };
  /**
   * Where a request goes: `null` for this computer's own engine. Rejects, as
   * the program does, for a computer that is not there or not on.
   */
  const machineAsked = async (machine: string | null | undefined): Promise<"server" | "other" | null> => {
    if (machine == null || machine === "") return null;
    if (joinedAs === null) throw new Error(NOT_JOINED);
    if (machine === joinedAs.device) return null;
    if ((machine === MOCK_LAPTOP || machine === MOCK_WORKSHOP) && othersShown) {
      // (Laptop is off, but Connect's copy answers for it.)
      if (lineTo(machine) === null) {
        await pause(1500);
        if (lineTo(machine) === null) throw new Error(`${nameOf(machine)} cannot be reached right now.`);
      }
      return "other";
    }
    if (machine !== MOCK_SERVER || !serverKnown()) throw new Error(NOT_PART);
    // A machine that is off is not waited for.
    if (serverIs === "off") throw new Error(serverOff);
    if (!serverReached()) {
      // (The program waits two minutes for it; the preview does not.)
      await pause(1500);
      if (!serverReached()) throw new Error(serverUnreachable);
    }
    return "server";
  };
  /** The pretend terminals: what each printed, and what is being typed on its line. */
  interface Shell {
    info: TerminalInfo;
    kept: string[];
    seq: number;
    line: string;
    followed: boolean;
    /** It belongs to a thread on Server: what it prints is said by Server. */
    far: boolean;
    /** A sign-in screen (`sign_in_terminal`): the provider it signs in to; it belongs to no thread. */
    signIn?: string;
  }
  const shells = new Map<string, Shell>();
  const promptOf = (shell: Shell) => (shell.far ? `sam@server:${shell.info.cwd}$ ` : `PS ${shell.info.cwd}> `);
  const shellPrints = (shell: Shell, text: string) => {
    const data = btoa(String.fromCharCode(...new TextEncoder().encode(text)));
    shell.kept.push(data);
    shell.seq += 1;
    if (shell.followed) (shell.far ? serverTell : tell)({ terminal_output: { id: shell.info.id, data, seq: shell.seq } });
  };
  /**
   * Antigravity's followed sign-in: Google's page, which ends by showing a
   * code to paste (`good`: it goes through; `nobody`: it said so but nobody
   * is signed in; anything else: Google refuses it). Its one sign-in is the
   * whole computer's: signed in again, the account it has stays.
   */
  let agyBrowser: AgyBrowser = "goes";
  const antigravitySignIn = async (device: boolean, codeFree: boolean, againAccount?: Account): Promise<Response> => {
    await pause(900);
    const id = `agy-sign-in-${Date.now()}`;
    const step: SignInStep = {
      id,
      provider: "antigravity",
      address:
        "https://accounts.google.com/o/oauth2/auth?client_id=preview.apps.example&redirect_uri=https%3A%2F%2Fantigravity.example%2Foauth-callback&response_type=code&state=preview",
      opened: !device,
      wants_code: true,
      ends_with_code: true,
    };
    const finish = () => {
      const had =
        againAccount !== undefined
          ? (accounts.find((account) => account.id === againAccount.id) ?? againAccount)
          : accounts.find((account) => account.provider === "antigravity");
      if (had !== undefined) {
        const { signed_out: _out, usage_check_failed: _failed, ...rest } = had;
        const account: Account = { ...rest };
        accounts = accounts.map((entry) => (entry.id === account.id ? account : entry));
        tell({ accounts }, { sign_in_done: { id, provider: "antigravity", account } });
        return;
      }
      const account: Account = {
        id: `a-${Date.now()}`,
        provider: "antigravity",
        kind: "subscription",
        label: "Antigravity",
        identity: "Google account (signed in to Antigravity on this computer)",
        usage: [],
        exhausted_until: null,
        paused: false,
        created_at: new Date().toISOString(),
        base_url: null,
        // As Antigravity names the plan once a thread has run on it (the
        // usage card shows it in place of "No reading yet").
        plan: "Google AI Pro",
      };
      accounts = [...accounts, account];
      tell({ accounts }, { sign_in_done: { id, provider: "antigravity", account } });
    };
    signIns.set(id, finish);
    // At this computer, asked without a code: its program opens the browser
    // itself (`octetMock.agyBrowser` says how that goes).
    if (!codeFree || device) return { sign_in: step };
    if (agyBrowser === "no_browser") {
      return { sign_in: { ...step, opened: false, why_code: "Antigravity could not open a browser here, so it gives a code instead." } };
    }
    if (agyBrowser === "older") {
      return { sign_in: { ...step, why_code: "This version of Antigravity cannot sign in without a code, so it gives a code instead." } };
    }
    const inBrowser: SignInStep = { id, provider: "antigravity", opened: true };
    if (agyBrowser === "later") {
      // Refused after a moment: the dialog turns into the code way.
      setTimeout(() => {
        if (!signIns.has(id)) return;
        tell({ sign_in_changed: { ...step, opened: false, why_code: "Antigravity could not open a browser here, so it gives a code instead." } });
      }, 2000);
    } else {
      // "Approved in the browser" after a while, by itself.
      setTimeout(() => {
        if (signIns.delete(id)) finish();
      }, 3000);
    }
    return { sign_in: inBrowser };
  };
  /** What is typed into a pretend sign-in screen: a line, then it ends. */
  const signInTyped = (shell: Shell, provider: string, text: string) => {
    const name = SUBSCRIPTIONS.find((entry) => entry.id === provider)?.name ?? provider;
    for (const key of text) {
      if (!shells.has(shell.info.id)) return;
      if (key === "\x7f") {
        if (shell.line !== "") {
          shell.line = shell.line.slice(0, -1);
          shellPrints(shell, "\b \b");
        }
        continue;
      }
      if (key === "\x03") {
        shellPrints(shell, "^C\r\nError: The sign-in was given up, so no account was added.\r\n");
        shells.delete(shell.info.id);
        tell({ terminal_ended: { id: shell.info.id, code: 1 } });
        return;
      }
      if (key !== "\r") {
        if (key >= " ") {
          shell.line += key;
          shellPrints(shell, key);
        }
        continue;
      }
      const ok = shell.line.trim().toLowerCase() === "y";
      shell.line = "";
      const had = accounts.find((account) => account.provider === provider);
      let said: string;
      if (!ok) said = "Error: The sign-in was not completed, so no account was added.";
      else if (had !== undefined) said = `Signed in to ${name} again. The account "${had.label}" uses this sign-in.`;
      else {
        const account: Account = {
          id: `a-${Date.now()}`,
          provider,
          kind: "subscription",
          label: name,
          identity: "sam@example.com",
          usage: [],
          exhausted_until: null,
          paused: false,
          created_at: new Date().toISOString(),
          base_url: null,
          ...(checksUsage(provider, "subscription") ? { usage_check: true } : {}),
        };
        accounts = [...accounts, account];
        said = `Connected ${name} account "${account.label}" (sam@example.com).`;
        tell({ accounts });
      }
      shellPrints(shell, `\r\n${said}\r\n`);
      shells.delete(shell.info.id);
      // The program has ended: a moment later, as a real one does.
      setTimeout(() => tell({ terminal_ended: { id: shell.info.id, code: ok ? 0 : 1 } }), 200);
      return;
    }
  };
  const shellsChanged = (thread: string) =>
    (serverThreads.has(thread) ? serverTell : tell)({
      terminals: { thread, terminals: [...shells.values()].map((shell) => shell.info).filter((info) => info.thread === thread) },
    });
  /** A thread's requests of the AI's questions that wait for an answer, oldest first, as its log has them (`questions`). */
  const openQuestionsOf = (threadId: string): { id: string; questions: AskedQuestion[] }[] => {
    const open: { id: string; questions: AskedQuestion[] }[] = [];
    for (const event of live(events.get(threadId) ?? [])) {
      const kind = event.kind;
      if (kind.type === "question_request") open.push({ id: kind.id, questions: kind.questions });
      else if (kind.type === "question_resolved") {
        const at = open.findIndex((asked) => asked.id === kind.id);
        if (at !== -1) open.splice(at, 1);
      } else if (kind.type === "turn_completed") open.length = 0;
    }
    return open;
  };
  /**
   * What the engine records itself around the AI's questions (`questions`): a
   * turn that ends (stopped, failed, its AI program gone) while a question is
   * open first closes it, `question_resolved` with `dismissed: true`.
   */
  const withQuestionsClosed = (threadId: string, kinds: EventKind[]): EventKind[] => {
    if (!kinds.some((kind) => kind.type === "turn_completed") || !threads.has(threadId) || !capable(QUESTIONS)) return kinds;
    const open = openQuestionsOf(threadId).map((asked) => asked.id);
    const told: EventKind[] = [];
    for (const kind of kinds) {
      if (kind.type === "question_request") open.push(kind.id);
      else if (kind.type === "question_resolved") {
        const at = open.indexOf(kind.id);
        if (at !== -1) open.splice(at, 1);
      } else if (kind.type === "turn_completed") {
        for (const id of open) told.push({ type: "question_resolved", id, answers: [], dismissed: true });
        open.length = 0;
      }
      told.push(kind);
    }
    return told;
  };
  const QUESTION_KINDS = new Set(["question_request", "question_resolved", "turn_completed"]);
  /** `false`: an engine with the questions from before the meta's `asks_question` (`octetMock.questionMarks(false)`). */
  let marksQuestions = true;
  /** The thread's meta says whether a question is open (`asks_question`), kept current as they open and close. */
  const noteAsking = (threadId: string) => {
    const known = threads.get(threadId);
    if (known === undefined) return;
    const asks = capable(QUESTIONS) && marksQuestions && openQuestionsOf(threadId).length > 0;
    if (asks === (known.meta.asks_question === true)) return;
    update(threadId, (thread) => {
      if (asks) thread.meta.asks_question = true;
      else delete thread.meta.asks_question;
    });
  };
  const emit = (threadId: string, ...kinds: EventKind[]) => {
    const told = withQuestionsClosed(threadId, kinds);
    tell(...log(threadId, ...told).map((event) => ({ event: { thread: threadId, event } })));
    if (told.some((kind) => QUESTION_KINDS.has(kind.type))) noteAsking(threadId);
  };
  const update = (threadId: string, change: (snapshot: ThreadSnapshot) => void) => {
    const snapshot = structuredClone(threads.get(threadId)!);
    change(snapshot);
    snapshot.meta.updated_at = new Date().toISOString();
    threads.set(threadId, snapshot);
    tell({ thread: snapshot });
    return snapshot;
  };

  /** The threads a window has open: their turns ending is seen, so they are not marked. */
  const watched = new Set<string>();
  const tellAutomations = () => tell({ automations });

  /** Start an automation's run in a new thread; it "finishes" a few seconds later. */
  const runAutomation = (automation: Automation): ThreadSnapshot => {
    const started = new Date();
    const id = `t${started.getTime()}`;
    const made = thread(id, runTitle(automation.name, started), automation.project_dir, "running", 0, {
      target: automation.target ?? { provider: "claude", model: "opus", effort: "high" },
      profile: automation.profile ?? null,
      permission: automation.permission ?? "ask",
      // An unattended run gets its own copy where the project is in git.
      isolation: automation.isolation === "folder" || automation.project_dir === NOTES ? "folder" : "copy",
      workspace:
        automation.isolation === "folder" || automation.project_dir === NOTES
          ? null
          : copyOf(id, automation.project_dir, `octet/automation-${id.slice(-8)}`),
      automation: automation.id,
      unread: false,
    });
    made.usage = null;
    threads.set(id, made);
    tell({ thread: made });
    emit(id, { type: "user_message", text: automation.prompt }, { type: "turn_started", target: made.meta.target, account: "a1" });
    automations = automations.map((entry) =>
      entry.id === automation.id ? { ...entry, last_run: started.toISOString(), last_thread: id } : entry,
    );
    tellAutomations();
    setTimeout(() => {
      if (threads.get(id)?.meta.status !== "running") return;
      emit(
        id,
        { type: "assistant_message", text: `Done: this is the pretend result of “${automation.name}”.` },
        { type: "turn_completed", stop: "completed" },
      );
      const seen = watched.has(id);
      update(id, (now) => {
        now.meta.status = "idle";
        // Nobody had it open when it finished: it waits to be looked at.
        now.meta.unread = !seen;
      });
      if (!seen) tell({ alert: { thread: id, title: "Finished", text: made.meta.title } });
    }, 5000);
    return made;
  };

  /** What the engine's tick does: start what is due, and say when each runs next. */
  if (!OLD) {
    setInterval(() => {
      const now = new Date();
      for (const automation of automations) {
        if (!automation.enabled || !automation.next_run || Date.parse(automation.next_run) > now.getTime()) continue;
        automations = automations.map((entry) =>
          entry.id === automation.id
            ? entry.schedule.kind === "once"
              ? { ...entry, enabled: false, next_run: null }
              : { ...entry, next_run: nextRun(entry.schedule, now) }
            : entry,
        );
        runAutomation(automation);
      }
    }, 20_000);
  }

  /** Pretend to answer: a little thinking, a tool, then text piece by piece. */
  const answer = (threadId: string) => {
    const snapshot = threads.get(threadId)!;
    update(threadId, (thread) => (thread.meta.status = "running"));
    emit(threadId, { type: "turn_started", target: snapshot.meta.target, account: snapshot.meta.account });
    const words =
      "Here is a **sample answer** from the pretend engine. It arrives piece by piece, the way a real one does, so the screen can be seen while text is being written.\n\n- First point\n- Second point with `code`".split(
        " ",
      );
    let at = 0;
    const timer = setInterval(() => {
      if (threads.get(threadId)?.meta.status !== "running") return clearInterval(timer);
      if (at < words.length) {
        handlers?.notify([
          { event: { thread: threadId, event: { ts: new Date().toISOString(), kind: { type: "assistant_delta", text: words[at++] + " " } } } },
        ]);
        return;
      }
      clearInterval(timer);
      emit(threadId, { type: "assistant_message", text: words.join(" ") }, { type: "turn_completed", stop: "completed" });
      const ended = update(threadId, (thread) => (thread.meta.status = "idle"));
      // The end of a turn tells the project's windows (`project_merge`).
      const project = capable(PROJECT_MERGE) ? copyProject(ended) : undefined;
      if (project !== undefined) tellWork(project);
    }, 60);
  };

  // ───────── the AI's questions with choices (capability `questions`; see QUESTIONS_START) ─────────

  // (A thread's open requests: `openQuestionsOf`; closed by a turn's end and the
  // meta's `asks_question` kept current: `emit`, beside it.)
  /** Requests answered on another device whose `question_resolved` this window has not heard yet (`answeredElsewhere`). */
  const closedElsewhere = new Set<string>();
  /** The engine's checks of an answer (the contract's refusals, one plain sentence each). */
  const answersChecked = (questions: readonly AskedQuestion[], answers: readonly QuestionAnswer[]) => {
    const named = (question: AskedQuestion) => (question.header.trim() !== "" ? `“${question.header}”` : "The question");
    for (const given of answers) {
      if (!questions.some((question) => question.id === given.id)) throw new Error(`The answer names a question that was not asked (${given.id}).`);
    }
    for (const question of questions) {
      const given = answers.find((entry) => entry.id === question.id);
      const labels = given?.labels ?? [];
      const typed = given?.text.trim() ?? "";
      const unknown = labels.find((label) => !question.options.some((option) => option.label === label));
      if (unknown !== undefined) throw new Error(`“${unknown}” is not one of the options of ${named(question).replace(/^The/, "the")}.`);
      if (!question.multiple && labels.length > 1) throw new Error(`${named(question)} takes one option, not several.`);
      if (!question.other && typed !== "") throw new Error(`${named(question)} takes one of its options, not a typed answer.`);
      if (labels.length === 0 && typed === "") throw new Error(`${named(question)} has no answer.`);
    }
  };

  // ───────── carrying on by itself (capability `carry_on`) ─────────
  //
  // A thread's turn fails, and it waits to carry on by itself. In the console:
  //
  //   octetMock.waitLimit("t4")         it waits for a limit that resets in 12 minutes (and carries on then)
  //   octetMock.waitBusy("t4")          … for a busy service: 30 seconds
  //   octetMock.waitOffline("t4")       … for the connection to come back (no time)
  //   octetMock.waitAgain("t4")         … for a busy service, the second try: a minute
  //   octetMock.refuseContinue(true)    the engine refuses *Continue now* (the account is still out)
  //   octetMock.carryOn(false)          the engine is from before carrying on by itself (`?nocarry` starts so)
  //
  // *Continue now* carries on (Octet's own message, then an answer), *Cancel*
  // ends the wait with a line, and so do a message sent and Stop.
  /** When each waiting thread carries on by itself. */
  const carryTimers = new Map<string, ReturnType<typeof setTimeout>>();
  let refusesContinue = false;
  const CARRY_ON_TEXT = "Carry on from where you stopped.";
  const clockOf = (at: Date) => `${String(at.getHours()).padStart(2, "0")}:${String(at.getMinutes()).padStart(2, "0")}`;
  const accountLabel = (id: string) => accounts.find((account) => account.id === threads.get(id)?.meta.account)?.label ?? "Work";
  const stopTimer = (id: string) => {
    clearTimeout(carryTimers.get(id));
    carryTimers.delete(id);
  };
  /** The wait ends without carrying on, with the engine's line (`null`: none, a message of the person's ends it). */
  const endWait = (id: string, line: string | null) => {
    stopTimer(id);
    if (threads.get(id)?.meta.waiting == null) return;
    update(id, (now) => {
      now.meta.waiting = null;
      if (now.meta.status === "error") now.meta.status = "idle";
      if (line === null) now.meta.carried_on = 0;
    });
    if (line !== null) emit(id, { type: "info", text: line });
  };
  const carryOnNow = (id: string) => {
    stopTimer(id);
    update(id, (now) => {
      now.meta.waiting = null;
      now.meta.carried_on = (now.meta.carried_on ?? 0) + 1;
    });
    emit(id, { type: "user_message", text: CARRY_ON_TEXT, by_octet: true });
    answer(id);
  };
  const startWait = (id: string, reason: WaitReason, attempt: number, seconds: number | null): string => {
    if (!carriesOn) return "This engine is from before carrying on by itself: octetMock.carryOn(true) first.";
    const snapshot = threads.get(id);
    if (!snapshot) return `There is no thread ${id} on this computer.`;
    stopTimer(id);
    const since = new Date();
    const until = seconds === null ? null : new Date(since.getTime() + seconds * 1000);
    const clock = until === null ? "" : clockOf(until);
    const label = accountLabel(id);
    const again = seconds === null ? "" : seconds < 60 ? `${seconds} seconds` : seconds === 60 ? "1 minute" : `${seconds / 60} minutes`;
    const message =
      reason === "signed_out"
        ? `Signed out of ${SUBSCRIPTIONS.find((p) => p.id === snapshot.meta.target.provider)?.name ?? snapshot.meta.target.provider} (${label}). Sign in again to carry on.`
        : reason === "limit"
          ? `Octet will carry on by itself at ${clock}, when the limit of “${label}” resets.`
          : reason === "overloaded"
            ? `Claude Code is busy. Octet will try again in ${again}.`
            : "Octet cannot reach Claude Code. It will carry on when the connection is back.";
    const failure: Extract<EventKind, { type: "error" }> =
      reason === "signed_out"
        ? { type: "error", message: "Not logged in. Please sign in again.", kind: "auth" }
        : reason === "limit"
          ? { type: "error", message: `You've hit your limit · resets ${clock}`, kind: "limit" }
          : reason === "overloaded"
            ? { type: "error", message: "API Error: 529 Overloaded. The service is too busy right now.", kind: "overloaded" }
            : { type: "error", message: "Unable to connect to API (ECONNREFUSED)", kind: "offline" };
    emit(
      id,
      { type: "turn_started", target: snapshot.meta.target, account: snapshot.meta.account },
      failure,
      { type: "turn_completed", stop: "failed" },
      { type: "info", text: message },
    );
    const seen = watched.has(id);
    update(id, (now) => {
      now.meta.status = "error";
      now.meta.waiting = {
        reason,
        until: until?.toISOString() ?? null,
        since: since.toISOString(),
        attempt,
        message,
        auto_continue: true,
      };
      // (Nobody had it open: it is marked, as a failed turn is; the list does not count it.)
      if (!seen) now.meta.unread = true;
    });
    if (reason === "limit") tell({ alert: { thread: id, title: `Waiting until ${clock}: ${snapshot.meta.title}`, text: message } });
    if (seconds !== null) {
      carryTimers.set(
        id,
        setTimeout(() => {
          const current = threads.get(id)?.meta.waiting;
          if (current?.since === since.toISOString() && current.auto_continue !== false) carryOnNow(id);
        }, seconds * 1000),
      );
    }
    return `“${snapshot.meta.title}” waits: ${message}`;
  };
  Object.assign((globalThis as unknown as { octetMock: Record<string, unknown> }).octetMock, {
    waitLimit: (id = "t4") => startWait(id, "limit", 1, 12 * 60),
    waitBusy: (id = "t4") => startWait(id, "overloaded", 1, 30),
    waitOffline: (id = "t4") => startWait(id, "offline", 1, null),
    waitSignedOut: (id = "t4") => startWait(id, "signed_out", 0, null),
    waitAgain: (id = "t4") => startWait(id, "overloaded", 2, 60),
    refuseContinue: (refuses: boolean) => {
      refusesContinue = refuses === true;
      return refusesContinue ? "The engine refuses Continue now (the account is still out)." : "The engine carries on when asked.";
    },
    carryOn: (on: boolean) => {
      carriesOn = on !== false;
      // As an engine replaced by another: the window reads anew what it can do.
      handlers?.disconnected();
      setTimeout(() => handlers?.connected("0.3.0"), 50);
      tellConnect();
      return carriesOn ? "The engine carries on by itself." : "The engine is from before carrying on by itself.";
    },
    suggest: (on: boolean) => {
      suggests = on !== false;
      return suggests ? "The small model suggests texts when asked." : "The small model has no suggestion this time.";
    },
  });

  // ───────── steps, the held queue and a new conversation ─────────
  //
  //   octetMock.held("t3")              the thread stops with its queue held ("Held — not sent", and Resume)
  //   octetMock.refuseEdit(true)        changing a queued message is refused: it "has already been sent"
  //   octetMock.refuseClear(true)       a new conversation is refused, as while the AI works
  //   octetMock.refuseDelete(true)      deleting a thread is refused, with the engine's sentence
  //   octetMock.refuseRewind(true)      going back is refused afterwards, as by the thread's worker (an error event)
  //   octetMock.deletedElsewhere("t6")  a thread is deleted from another window: this one only hears of it
  //   octetMock.without("clear")        the engine does not list that capability (step_changes, queue_held,
  //                                     queue_edit, clear or sign_in_terminal); octetMock.without(null) lists them all again
  //
  // Signing in: Antigravity is followed (paste `good`, `nobody`, or anything
  // else for Google's refusal); Cursor and the other programs show their own
  // sign-in screen in the dialog (type y and Enter: it went through; anything
  // else: it did not). At this computer Antigravity signs in without a code,
  // in the browser it opens itself, and is approved after a moment;
  //   octetMock.agyBrowser("no_browser")  it cannot open a browser: the code way at once, saying why
  //   octetMock.agyBrowser("older")       a version that cannot do it: the code way, saying why
  //   octetMock.agyBrowser("later")       refused after a moment: the dialog turns into the code way
  //   octetMock.agyBrowser("goes")        as at first
  //
  // Merging the billing API's threads (`project_merge`):
  //   octetMock.checkFails(true)        the check after a Merge all fails ("npm test" prints a failure)
  //   octetMock.clashLater("t12")       in the next Merge all, that thread clashes once one before it is merged
  //
  // GitHub (`github_accounts`): accounts Work (a token) and Personal (no
  // longer usable); the billing API is acme/billing-api, from origin, as Work.
  //   octetMock.shopNoRemote(true)      the shop site's folder has no remote, so Create on GitHub… can make one
  //
  // Copying a project from this PC (`project_send`):
  //   octetMock.packFails(true)         the next pack on this computer fails with a locked-file error
  //   octetMock.unpackFails(true)       the next copy unpacked on the other computer fails with a truncated-file error
  //
  // "Why are invoices sent twice?" has three steps (the first changed
  // nothing); "Upgrade to the new payments library" has no records, so the
  // Changes pane says why there are no steps.
  /** The capabilities this engine leaves out (`octetMock.without`). */
  const lacking = new Set<string>();
  /** The capabilities Server's engine leaves out (`octetMock.without`). */
  const serverLacking = new Set<string>();
  const serverCapabilities = () => SERVER_CAPABILITIES.filter((name) => !serverLacking.has(name));
  const serverFolderMap = new Map<string, FolderEntry[]>(
    [...SERVER_FOLDERS].map(([dir, entries]) => [dir, entries.map((entry) => ({ ...entry }))]),
  );
  let packSeq = 0;
  let packFailsNext = false;
  let unpackFailsNext = false;
  const activePacks = new Map<string, { dropped: boolean; timers: ReturnType<typeof setTimeout>[] }>();
  const readyPacks = new Set<string>();
  const activeSends = new Map<string, () => void>();
  // The projects (`project_pages`): the folders the threads work for, and
  // those recorded by `project_set`; the spring sale's page was recorded
  // and its folder deleted since, so it is listed as not there.
  const projectRecords: { dir: string; name?: string | null; pinned: boolean; check?: string | null }[] = [
    { dir: GONE, name: "Spring sale page", pinned: false },
    // The billing API checks itself after a Merge all (`project_merge`).
    { dir: API, pinned: false, check: "npm test" },
  ];
  const missingFolders = new Set([projectKey(GONE)]);
  // GitHub (`github_accounts`): each stand-in from the same picture.
  const githubAccounts: GithubAccount[] = GITHUB_ACCOUNTS_START.map((account) => ({ ...account }));
  const githubProjects: typeof GITHUB_PROJECTS_START = JSON.parse(JSON.stringify(GITHUB_PROJECTS_START));
  const toPull: Record<string, number> = { ...TO_PULL_START };
  /** Whether this window asked for the accounts (it is then told of changes). */
  let githubAsked = false;
  const githubAccount = (id: string) => {
    const found = githubAccounts.find((account) => account.id === id);
    if (found === undefined) throw new Error(GITHUB_NO_SUCH);
    return found;
  };
  const tellGithub = () => {
    if (githubAsked) tell({ github_accounts: githubAccounts.map((account) => ({ ...account })) });
  };
  // A project's servers (`project_servers`): each stand-in from the same picture.
  const servers: ServerInfo[] = JSON.parse(JSON.stringify(SERVERS_START));
  /** Whether this window asked for servers (it is then told of changes). */
  let serversAsked = false;
  /** Wrong passphrases in a row, and until when unlocking waits. */
  let serverWrong = 0;
  let serverWaitUntil = 0;
  /**
   * The pretend key store: for each server, the passphrase its key is locked
   * with ("" for a key without one). Only the pretend program writes it, and
   * only the pretend engine reads it; nothing else of the page sees it.
   */
  const serverKeys = new Map<string, string>([
    ["srv-staging", ""],
    ["srv-db", MOCK_SERVER_PASSPHRASE],
    ["srv-old", ""],
  ]);
  /** The key store is files (as on Linux, or `OCTET_SECRET_STORE=file`): a key must have a passphrase (`octetMock.serverKeysLocked`). */
  let serverKeysLocked = false;
  /** What the pretend "Choose the server's private key file" dialog hands back (`octetMock.keyFile`). */
  let keyFileChosen: string | null = "C:\\Users\\sam\\keys\\deploy_ed25519";
  /** The server questions waiting, by their id: the tool call each answers. */
  const serverUses = new Map<string, { thread: string; call: string }>();
  // This computer's secrets (`secrets`): each stand-in from the same picture.
  let secretList: SecretInfo[] = SECRETS_START.map((secret) => ({ ...secret }));
  /**
   * The pretend key store: each secret's value, and the passphrase of the
   * lock ("" for none). Only the pretend program writes them and only the
   * pretend engine reads them; nothing else of the page sees them.
   */
  const secretValues = new Map<string, string>(Object.entries(SECRET_VALUES_START));
  let secretsPassphraseKept = MOCK_SECRETS_PASSPHRASE;
  /** The lock is open in the pretend engine's memory. */
  let secretsOpen = false;
  /** The key store is files (as on Linux, or `OCTET_SECRET_STORE=file`): a passphrase is required (`octetMock.secretsOnFiles`). */
  let secretsOnFiles = false;
  /** Whether this window asked for the secrets (it is then told of changes). */
  let secretsAsked = false;
  let secretWrong = 0;
  let secretWaitUntil = 0;
  /** The secret questions waiting, by their id: the tool call each answers. */
  const secretUses = new Map<string, { thread: string; call: string }>();
  const secretsListed = (): SecretList => ({
    secrets: secretList.map((secret) => ({ ...secret })),
    lock: secretsPassphraseKept === "" ? "none" : secretsOpen ? "open" : "locked",
    lock_required: secretsOnFiles,
  });
  const tellSecrets = () => {
    if (secretsAsked) tell({ secrets: secretsListed() });
  };
  const secretNamed = (name: string) => {
    const found = secretList.find((secret) => secret.name === name);
    if (found === undefined) throw new Error(SECRET_NO_SUCH);
    return found;
  };
  /** The engine's checks of a secret's value (in bytes, as the key store holds it). */
  const secretValueChecked = (value: string) => {
    if ([...value].length < 8) throw new Error("A secret's value needs at least 8 characters: a shorter one cannot be kept out of what a command prints.");
    if (new TextEncoder().encode(value).length > 14 * 1024) throw new Error("A secret's value can be at most 14 KB.");
  };
  const secretNoteTidied = (note: string) => {
    if (/[\r\n]/.test(note.trim())) throw new Error("A secret's note is one line.");
    if ([...note.trim()].length > 300) throw new Error("A secret's note can be at most 300 characters.");
    return note.trim();
  };
  /** A value can be written now: with the lock open, or without one where the key store allows that. */
  const secretsWritable = () => {
    if (secretsPassphraseKept === "" && secretsOnFiles) throw new Error(SECRET_NEEDS_LOCK);
    if (secretsPassphraseKept !== "" && !secretsOpen) throw new Error(SECRET_LOCKED);
  };
  /** A passphrase typed for the lock: wrong ones counted, five in a row wait a minute (the rule of servers' keys). */
  const secretsPassphraseRight = (typed: string) => {
    if (Date.now() < secretWaitUntil) throw new Error(SECRET_WAIT);
    if (typed !== secretsPassphraseKept) {
      secretWrong += 1;
      if (secretWrong >= 5) {
        secretWrong = 0;
        secretWaitUntil = Date.now() + 60_000;
      }
      throw new Error(SECRET_WRONG);
    }
    secretWrong = 0;
    secretWaitUntil = 0;
  };
  const serverOf = (id: string) => {
    const found = servers.find((server) => server.id === id);
    if (found === undefined) throw new Error(SERVER_NO_SUCH);
    return found;
  };
  const serversIn = (key: string) => servers.filter((server) => projectKey(server.project) === key).map((server) => ({ ...server }));
  const tellServers = (project: string) => {
    if (serversAsked) tell({ servers: { project, servers: serversIn(projectKey(project)) } });
  };
  /** The checks the engine makes of what a window gives for a server. */
  const serverFields = (fields: { name?: string; host?: string; user?: string; note?: string; port?: number }) => {
    if (fields.name !== undefined && !/^[A-Za-z0-9_-]{1,40}$/.test(fields.name.trim())) {
      throw new Error("A server's name is 1 to 40 letters, digits, - and _.");
    }
    if (fields.host !== undefined && !/^[^\s/@\\-][^\s/@\\]{0,252}$/.test(fields.host.trim())) {
      throw new Error("A server's host is its name or address, such as example.com or 203.0.113.5.");
    }
    if (fields.user !== undefined && !/^[^\s@:/-][^\s@:/]{0,63}$/.test(fields.user.trim())) {
      throw new Error("A server's user is the name Octet signs in as, such as deploy.");
    }
    if (fields.note !== undefined && /[\r\n]/.test(fields.note.trim())) throw new Error("A server's note is one line.");
    if (fields.note !== undefined && fields.note.trim().length > 300) throw new Error("A server's note can be at most 300 characters.");
    if (fields.port !== undefined && (fields.port < 1 || fields.port > 65535)) throw new Error("A server's port is a number from 1 to 65535.");
  };
  const serverNameTaken = (key: string, name: string, but?: string) =>
    servers.some((other) => other.id !== but && projectKey(other.project) === key && other.name.toLowerCase() === name.trim().toLowerCase());
  const projectsRemoving = new Set<string>();
  const allThreads = () => [...threads.values(), ...archived.values()];
  /** The project a thread works for: none for a sub-agent, a thread without a project, or one in Octet's own folders. */
  const projectOf = (thread: ThreadSnapshot): string | undefined => {
    const key = projectKey(thread.meta.project_dir);
    const own = [COPIES, CHATS].some((folder) => key === projectKey(folder) || key.startsWith(`${projectKey(folder)}\\`));
    return thread.meta.parent || thread.meta.no_project === true || own ? undefined : key;
  };
  /** A folder a window named for a project, as compared; refused when it is not a full path or is Octet's own. */
  const projectFolder = (dir: string): string => {
    if (!/^([a-zA-Z]:[\\/]|\\\\|\/)/.test(dir)) throw new Error("That is not a folder's full path.");
    const key = projectKey(dir);
    if ([COPIES, CHATS].some((folder) => key === projectKey(folder) || key.startsWith(`${projectKey(folder)}\\`))) {
      throw new Error("That folder is one of Octet's own, not a project.");
    }
    return key;
  };
  /** The list as the engine gives it: each folder once (as its threads write it), pinned first, then by the name shown. */
  const projectList = (): ProjectInfo[] => {
    const found = new Map<string, ProjectInfo>();
    for (const record of projectRecords) {
      found.set(projectKey(record.dir), {
        dir: record.dir,
        name: record.name ?? null,
        pinned: record.pinned,
        exists: true,
        ...(capable(PROJECT_MERGE) && record.check ? { check: record.check } : {}),
      });
    }
    if (capable(GITHUB)) {
      for (const project of found.values()) {
        const github = githubProjects[projectKey(project.dir)];
        if (github === undefined) continue;
        project.repository = { ...github.repository };
        project.remote = github.remote;
        if (github.github_account !== null) project.github_account = github.github_account;
      }
    }
    for (const thread of allThreads()) {
      const key = projectOf(thread);
      if (key === undefined) continue;
      const known = found.get(key);
      if (known === undefined) found.set(key, { dir: thread.meta.project_dir, name: null, pinned: false, exists: true });
      else known.dir = thread.meta.project_dir;
    }
    const shown = (project: ProjectInfo) => (project.name ?? project.dir.split(/[\\/]/).pop() ?? project.dir).toLowerCase();
    // (As the engine orders them: by the characters' codes, not a language's rules.)
    const byCodes = (a: string, b: string) => (a < b ? -1 : a > b ? 1 : 0);
    // A folder directly inside the projects folder can go with its project (`project_files`).
    const projectsFolder = projectKey(settings.projects_dir ?? "C:\\Users\\sam\\Projects");
    const removable = (key: string) =>
      capable(PROJECT_FILES) && !missingFolders.has(key) && key.slice(0, key.lastIndexOf("\\")) === projectsFolder;
    return [...found.entries()]
      .map(([key, project]) => ({ ...project, exists: !missingFolders.has(key), ...(removable(key) ? { files_removable: true } : {}) }))
      .sort((a, b) => Number(b.pinned) - Number(a.pinned) || byCodes(shown(a), shown(b)) || byCodes(projectKey(a.dir), projectKey(b.dir)));
  };
  /** The projects a Merge all runs for, as compared. */
  const projectsMerging = new Set<string>();
  /** `octetMock.checkFails`: the check after a Merge all fails. */
  let checkFails = false;
  /** `octetMock.filesKept`: the next removal with its files cannot delete the folder (`project_files_kept`). */
  let filesKeptNext = false;
  /** `octetMock.clashLater`: these threads clash in a Merge all once a thread before them was merged. */
  const clashesLater = new Map<string, string[]>();
  // Each stand-in starts from the same picture (see MERGE_START).
  const MERGE_WORK: typeof MERGE_START = JSON.parse(JSON.stringify(MERGE_START));
  const PROJECT_BRANCHES: typeof BRANCHES_START = JSON.parse(JSON.stringify(BRANCHES_START));
  /** The threads of a project with a copy of their own, newest activity first. */
  const copiesOf = (key: string): ThreadSnapshot[] =>
    allThreads()
      .filter((thread) => projectOf(thread) === key && thread.meta.workspace)
      .sort((a, b) => (a.meta.updated_at < b.meta.updated_at ? 1 : a.meta.updated_at > b.meta.updated_at ? -1 : 0));
  const busyThread = (thread: ThreadSnapshot) => thread.meta.status === "running" || thread.meta.status === "waiting_approval";
  const mergeWork = (id: string) => (MERGE_WORK[id] ??= { ahead: 0, behind: 0, uncommitted: false, clashes: [], combining: null });
  /** A project's branch and its threads together, as the engine tells them. */
  const projectWork = (key: string): ProjectWork => {
    const kept = PROJECT_BRANCHES[key];
    if (kept === undefined || missingFolders.has(key)) return { branch: null, uncommitted: 0, to_push: null, remote: null, threads: [] };
    const threads = copiesOf(key).map((thread): ThreadWork => {
      const work = mergeWork(thread.meta.id);
      return {
        thread: thread.meta.id,
        branch: thread.meta.workspace!.branch,
        ahead: work.ahead,
        behind: work.behind,
        uncommitted: work.uncommitted,
        clashes: work.behind === 0 ? [] : [...work.clashes],
        combining: work.combining === null ? null : [...work.combining],
        working: busyThread(thread),
        put_away: false,
      };
    });
    const pull = capable(GITHUB) ? toPull[key] : undefined;
    return { ...kept, ...(pull === undefined ? {} : { to_pull: pull }), threads };
  };
  /** Tell the window the project's work changed (the engine tells only the windows that asked; this one always has). */
  const tellWork = (key: string) => {
    const project = projectList().find((listed) => projectKey(listed.dir) === key);
    if (project) tell({ project_work: { dir: project.dir, work: projectWork(key) } });
  };
  /** A thread's project, as compared, when it has a copy of its own. */
  const copyProject = (thread: ThreadSnapshot) => (thread.meta.workspace ? projectOf(thread) : undefined);
  /** A thread was merged into its project's branch: every other copy of the project is that much behind it now. */
  const branchMoved = (key: string, merged: string, commits: number) => {
    for (const thread of copiesOf(key)) if (thread.meta.id !== merged) mergeWork(thread.meta.id).behind += commits;
  };
  // The programs' versions (`provider_updates`): both Claude Code and Codex
  // have a newer one out; Claude Code's waits while "Add a dark theme…" works
  // (t3), Codex's can be run, its one idle thread put to rest first.
  // Antigravity says none.
  // `octetMock.updateFails(true)` makes the next update end as one that did not work.
  const programs = new Map<string, ProviderVersion>([
    ["claude", { provider: "claude", installed: "2.1.326", newest: "2.1.400", update: { command: "claude update", kind: "native" }, busy: false }],
    ["codex", { provider: "codex", installed: "0.169.0", newest: "0.170.0", update: { command: "npm install -g @openai/codex@latest", kind: "npm" }, busy: false, idle_threads: 1 }],
    ["antigravity", { provider: "antigravity", installed: null, newest: null, update: null, busy: false }],
    // Not installed, and Octet does not install it: its maker's page (capability `provider_install`). (Kimi Code: Cursor is signed in by the sign-in tests.)
    ["kimi", { provider: "kimi", installed: null, newest: null, update: null, busy: false, page: "https://moonshotai.github.io/kimi-code/en/guides/getting-started.html" }],
  ]);
  let updateFails = false;
  // Installing a program that is not installed (`provider_install`): `octetMock.notInstalled("claude")`
  // (or "codex", "antigravity") takes one away first; `octetMock.installFails(true)` makes the next
  // install end as one that did not work.
  const installer = pretendInstaller(programs, (...notes) => tell(...notes));
  /** A program as the engine tells it now: what is in use, and nothing newest while the switch is off. */
  const programNow = (known: ProviderVersion): ProviderVersion => {
    const working = [...threads.values()].some((thread) => thread.meta.target.provider === known.provider && thread.meta.status === "running");
    const name = known.provider === "claude" ? "Claude Code" : known.provider === "codex" ? "Codex" : "Antigravity";
    return {
      ...known,
      newest: settings.provider_updates === false ? null : known.newest,
      checked_at: settings.provider_updates === false ? null : new Date().toISOString(),
      ...(working ? { in_use: `${name} is working in a thread. Update it when the thread has finished.` } : {}),
    };
  };
  /** Update a pretend program: a few lines over a few seconds, then its end. */
  const updateProgram = (known: ProviderVersion) => {
    const name = known.provider === "claude" ? "Claude Code" : "Codex";
    const said = known.provider === "claude"
      ? ["Checking for updates…", `Current version: ${known.installed}`, `Updating to ${known.newest}…`, "Downloading…", "Installed."]
      : ["npm warn deprecated something@1.0.0", "", "changed 1 package in 3s"];
    const fails = updateFails;
    updateFails = false;
    known.busy = true;
    // Its idle threads are put to rest first.
    known.idle_threads = 0;
    tell({ provider_version: programNow(known) });
    said.forEach((line, at) => setTimeout(() => tell({ provider_update: { provider: known.provider, lines: [line] } }), 500 * (at + 1)));
    setTimeout(() => {
      known.busy = false;
      const ok = !fails;
      if (ok) known.installed = known.newest ?? known.installed;
      const end = ok
        ? { ok: true, version: known.installed, text: `Updated to ${known.installed}.` }
        : { ok: false, version: known.installed, text: "The update did not work (it ended with code 1). What it printed is above." };
      tell({ provider_update: { provider: known.provider, lines: ok ? [] : [`error: could not update ${name}`], end } }, { provider_version: programNow(known) });
    }, 500 * (said.length + 1));
  };
  let refusesEdit = false;
  let refusesClear = false;
  let refusesDelete = false;
  let refusesRewind = false;
  Object.assign((globalThis as unknown as { octetMock: Record<string, unknown> }).octetMock, {
    refuseRewind: (on: boolean) => {
      refusesRewind = on !== false;
      return refusesRewind ? "Going back is refused by the thread's worker." : "Threads go back when asked.";
    },
    updateFails: (fails = true) => {
      updateFails = fails;
      return fails ? "The next update of a program does not work." : "Updates work.";
    },
    installFails: (fails = true) => {
      installer.failNext(fails);
      serverInstaller.failNext(fails);
      return fails ? "The next install of a program does not work." : "Installs work.";
    },
    fetchFails: (fails = true) => {
      installer.fetchFailsNext(fails);
      serverInstaller.fetchFailsNext(fails);
      return fails ? "The next installer cannot be fetched." : "Installers are fetched.";
    },
    notInstalled: (provider = "claude") => {
      const known = programs.get(provider);
      if (known === undefined) return `There is no program ${provider}.`;
      programs.set(provider, { provider, installed: null, newest: null, update: null, busy: false, install: installWay(provider, true) });
      // (An engine from before `provider_install` does not tell of one that is not installed.)
      if (capable(PROVIDER_INSTALL)) tell({ provider_version: programs.get(provider)! });
      return `${provider} is not installed on this computer now.`;
    },
    held: (id = "t3") => {
      const snapshot = threads.get(id);
      if (!snapshot) return `There is no thread ${id} on this computer.`;
      if (snapshot.queue.length === 0) return `“${snapshot.meta.title}” has nothing queued.`;
      if (snapshot.meta.status === "running" || snapshot.meta.status === "waiting_approval") {
        emit(id, { type: "turn_completed", stop: "interrupted" });
      }
      update(id, (now) => {
        now.meta.status = "idle";
        now.queue_held = true;
      });
      return `“${snapshot.meta.title}” stopped, and its ${snapshot.queue.length} queued messages are held.`;
    },
    refuseEdit: (on: boolean) => {
      refusesEdit = on !== false;
      return refusesEdit ? "Changing a queued message is refused." : "Queued messages can be changed.";
    },
    refuseClear: (on: boolean) => {
      refusesClear = on !== false;
      return refusesClear ? "A new conversation is refused." : "New conversations start when asked.";
    },
    refuseDelete: (on: boolean) => {
      refusesDelete = on !== false;
      return refusesDelete ? "Deleting a thread is refused." : "Threads are deleted when asked.";
    },
    /** A thread deleted from another window or device: this window only hears of it. */
    deletedElsewhere: (id = "t6") => {
      const known = anyThread(id);
      if (!known) return `There is no thread ${id} on this computer.`;
      threads.delete(id);
      archived.delete(id);
      tell({ thread_deleted: { thread: id } });
      return `“${known.meta.title}” was deleted elsewhere.`;
    },
    agyBrowser: (how: AgyBrowser) => {
      agyBrowser = how;
      return `Antigravity's sign-in without a code: ${how}.`;
    },
    /** How long a usage check takes (ms); or whether it fails (`fail`), finds subscriptions signed out (`signed_out`), or gets no reading (`no_answer`). */
    usageCheck: (ms: number | "fail" | "signed_out" | "no_answer") => {
      usageCheckWait = ms;
      if (ms === "fail") return "A usage check now fails.";
      if (ms === "signed_out") return "A usage check now finds subscriptions signed out.";
      if (ms === "no_answer") return "A usage check now gets no reading.";
      return `A usage check now takes ${ms} ms.`;
    },
    /** The dev page pretends to be the program on a computer, which saves screenshots (the browser pane's camera shows). */
    savesFiles: (on: boolean) => {
      pretendSavesFiles(on !== false);
      return on !== false
        ? "The page pretends to save files: open the browser pane again to see its camera."
        : "The page saves no files.";
    },
    /**
     * The AI of a thread asks to use a project's server (`project_servers`):
     * Octet's question, on the thread's card (`MOCK_SERVER_QUESTION`).
     */
    serverAsks: (id = "t15", first = false) => {
      if (anyThread(id) === undefined) return `There is no thread ${id}.`;
      // The AI's call of the tool, then Octet's question about it.
      const question = first ? MOCK_SERVER_FIRST_QUESTION : MOCK_SERVER_QUESTION;
      const call = `${question.id}-call`;
      const command = question.detail.split("\n\nFirst time:")[0];
      const server = first ? "worker" : "staging";
      emit(id, { type: "tool_call", id: call, name: "mcp__octet__server_run", input: { server, command } }, { ...question });
      serverUses.set(question.id, { thread: id, call });
      update(id, (thread) => (thread.meta.status = "waiting_approval"));
      return `“${anyThread(id)?.meta.title ?? id}” asks to run a command on ${server}.`;
    },
    /**
     * The AI of a thread asks to run a command with one of this computer's
     * secrets (`secrets`): Octet's question, on the thread's card
     * (`MOCK_SECRET_QUESTION`).
     */
    secretAsks: (id = "t15") => {
      if (anyThread(id) === undefined) return `There is no thread ${id}.`;
      const question = MOCK_SECRET_QUESTION;
      const call = `${question.id}-call`;
      emit(id, { type: "tool_call", id: call, name: "mcp__octet__secret_run", input: { command: question.detail } }, { ...question });
      secretUses.set(question.id, { thread: id, call });
      update(id, (thread) => (thread.meta.status = "waiting_approval"));
      return `“${anyThread(id)?.meta.title ?? id}” asks to run a command with the secret api-token.`;
    },
    /**
     * The AI of a thread asks a question with choices (`questions`): a fresh
     * request shaped like `MOCK_QUESTION_ONE`, and the thread waits for its
     * answer (with an alert when no window has it open). `request`: its id,
     * as an AI program started again reuses one (`ask-1` counted afresh).
     */
    questionAsks: (id = "t15", request = `q-asked-${Date.now().toString(36)}`) => {
      if (!capable(QUESTIONS)) return "This engine is from before the AI's questions with choices.";
      const asked = anyThread(id);
      if (asked === undefined) return `There is no thread ${id}.`;
      const first = MOCK_QUESTION_ONE.type === "question_request" ? MOCK_QUESTION_ONE.questions[0] : undefined;
      if (MOCK_QUESTION_ONE.type !== "question_request" || first === undefined) return "";
      emit(id, { ...MOCK_QUESTION_ONE, id: request });
      update(id, (thread) => (thread.meta.status = "waiting_approval"));
      if (!watched.has(id)) tell({ alert: { thread: id, title: `Needs your answer: ${first.header}`, text: asked.meta.title } });
      return `“${asked.meta.title}” asks: ${first.question}`;
    },
    /**
     * The open question of a thread was answered on another device just now:
     * this window has not heard yet, so its answer is refused (`questions`).
     */
    answeredElsewhere: (id = "t16") => {
      const open = openQuestionsOf(id)[0];
      if (open === undefined) return `“${anyThread(id)?.meta.title ?? id}” has no open question.`;
      closedElsewhere.add(`${id}/${open.id}`);
      return `The question ${open.id} was answered on another device: an answer from here is refused.`;
    },
    /**
     * The AI program of a thread goes in the middle of its turn: the turn
     * fails, and what it asked closes without an answer (`emit`, `questions`).
     */
    programGoes: (id = "t16") => {
      const known = threads.get(id);
      if (known === undefined) return `There is no thread ${id} on this computer.`;
      if (known.meta.status !== "running" && known.meta.status !== "waiting_approval") return `“${known.meta.title}” is not working.`;
      emit(
        id,
        { type: "error", message: "The AI program stopped unexpectedly (exit code 1)." },
        { type: "turn_completed", stop: "failed" },
      );
      update(id, (thread) => (thread.meta.status = "error"));
      return `The AI program of “${known.meta.title}” went.`;
    },
    /**
     * `false`: the engine has the AI's questions but is from before the
     * thread's `asks_question` (the list knows of a question only from a
     * thread's history); `true` again: the meta say it.
     */
    questionMarks: (on = true) => {
      marksQuestions = on !== false;
      for (const id of [...threads.keys()]) {
        if (marksQuestions) noteAsking(id);
        else if (threads.get(id)?.meta.asks_question !== undefined) update(id, (thread) => delete thread.meta.asks_question);
      }
      return marksQuestions ? "The threads' meta say when a question is open." : "The threads' meta say nothing of open questions.";
    },
    /**
     * The key store is files (as on Linux): the secrets need a passphrase, and
     * this computer has none yet, nor any secret (`secrets`).
     */
    secretsOnFiles: (on = true) => {
      secretsOnFiles = on !== false;
      if (secretsOnFiles) {
        secretList = [];
        secretValues.clear();
        secretsPassphraseKept = "";
        secretsOpen = false;
      }
      tellSecrets();
      return secretsOnFiles
        ? "The secrets are kept in files now: a passphrase is asked first."
        : "The secrets may be kept without a passphrase.";
    },
    /** The key store is files (as on Linux): a server's key must have a passphrase (`project_servers`). */
    serverKeysLocked: (on = true) => {
      serverKeysLocked = on !== false;
      return serverKeysLocked ? "A server's key must have a passphrase now." : "A server's key may be kept without a passphrase.";
    },
    /** What the pretend dialog for a server's key file hands back (`null`: the person cancels). */
    keyFile: (path: string | null) => {
      keyFileChosen = path;
      return path === null ? "Choosing a key file is cancelled." : `The key file chosen is ${path}.`;
    },
    /** The billing API's check fails after the next Merge all (`project_merge`). */
    checkFails: (on: boolean) => {
      checkFails = on !== false;
      return checkFails ? "The project's check now fails." : "The project's check passes.";
    },
    /** The next project removed with its files keeps its folder: a file in it is held open (`project_files`). */
    filesKept: (on = true) => {
      filesKeptNext = on !== false;
      return filesKeptNext ? "The next project removed with its files keeps its folder." : "Projects removed with their files lose their folder.";
    },
    /** In a Merge all, a thread clashes with what was merged before it (`project_merge`). */
    clashLater: (id = "t12", files: string[] = ["src/invoices/send.ts", "src/invoices/pdf.ts"]) => {
      clashesLater.set(id, files);
      return `“${anyThread(id)?.meta.title ?? id}” clashes once a thread before it is merged.`;
    },
    /** The shop site's folder has no remote (`github_accounts`): a repository can be made for it on GitHub. */
    shopNoRemote: (on = true) => {
      PROJECT_BRANCHES[projectKey(SHOP)]!.remote = on === false ? "origin" : null;
      tellWork(projectKey(SHOP));
      return on === false ? "The shop site has its remote again." : "The shop site's folder has no remote now.";
    },
    packFails: (on = true) => {
      packFailsNext = on !== false;
      return packFailsNext ? "The next project pack fails." : "Project packs succeed.";
    },
    unpackFails: (on = true) => {
      unpackFailsNext = on !== false;
      return unpackFailsNext ? "The next project unpack fails." : "Project unpacks succeed.";
    },
    without: (name: string | null, where?: "here" | "server") => {
      if (name === null) {
        lacking.clear();
        serverLacking.clear();
      } else if (where === "server") {
        serverLacking.add(name);
      } else {
        lacking.add(name);
      }
      // As an engine replaced by another: the window reads anew what it can do.
      if (where !== "server") {
        handlers?.disconnected();
        setTimeout(() => handlers?.connected("0.3.0"), 50);
      }
      tellConnect();
      if (where === "server" && serverIs === "on" && connectIs === "up") {
        setTimeout(() => handlers?.remoteConnected(MOCK_SERVER, SERVER_VERSION, false), 50);
      }
      const missing = new Set([...lacking, ...serverLacking]);
      return missing.size === 0 ? "The engine lists every capability." : `The engine does not list: ${[...missing].join(", ")}.`;
    },
  });
  /** A held queue goes on: its first message is sent now (the others wait their turn). */
  const releaseQueue = (id: string) => {
    const first = threads.get(id)?.queue[0];
    update(id, (thread) => {
      thread.queue_held = false;
      thread.queue = thread.queue.slice(1);
    });
    if (first === undefined) return;
    emit(id, { type: "user_message", text: first.text, ...(first.attachments?.length ? { attachments: first.attachments } : {}) });
    answer(id);
  };

  /** The thread, when its changes can be looked at (and, for `acting`, saved). */
  const reviewable = (id: string, acting: boolean): ThreadSnapshot => {
    const snapshot = threads.get(id)!;
    const busy = snapshot.meta.status === "running" || snapshot.meta.status === "waiting_approval";
    if (acting && busy) throw new Error("Wait until the AI has finished, or stop it first.");
    if (snapshot.meta.project_dir === NOTES || snapshot.meta.no_project === true) {
      throw new Error("This project is not a git repository, so Octet cannot show or save changes here.");
    }
    return snapshot;
  };

  const diffOf = (snapshot: ThreadSnapshot): DiffView =>
    diffs.get(snapshot.meta.id) ?? {
      files: [],
      patch: "",
      truncated: false,
      work_dir: snapshot.meta.workspace?.path ?? snapshot.meta.project_dir,
      branch: snapshot.meta.workspace?.branch ?? null,
      base: "4c1d9e7",
      uncommitted: false,
    };

  /** The `seq` of each message the files were recorded before: the thread's steps. */
  const recordedSeqs = (id: string): number[] => {
    const known = STEP_FILES.get(id);
    if (known !== undefined) return [...known.keys()];
    return live(events.get(id) ?? []).flatMap((event) => (event.kind.type === "checkpoint" ? [event.kind.message_seq] : []));
  };
  /** The files one step changed (`whole`: what the thread changed in all). */
  const stepFiles = (id: string, seq: number, whole: DiffView, steps: readonly DiffStep[]): readonly string[] => {
    const known = STEP_FILES.get(id)?.get(seq);
    if (known !== undefined) return known;
    return steps[steps.length - 1]?.seq === seq ? whole.files.map((file) => file.path) : [];
  };
  /** The thread's steps, oldest first, as every answer of an engine with `step_changes` lists them. */
  const stepsOf = (id: string, whole: DiffView): DiffStep[] => {
    const seqs = new Set(recordedSeqs(id));
    const said = live(events.get(id) ?? []).filter(
      (event): event is OctetEvent & { kind: Extract<EventKind, { type: "user_message" }> } =>
        event.kind.type === "user_message" && typeof event.seq === "number" && seqs.has(event.seq),
    );
    const steps: DiffStep[] = said.map((event, index) => ({
      seq: event.seq!,
      number: index + 1,
      text: event.kind.text,
      ts: event.ts,
      changed: false,
    }));
    return steps.map((step) => ({ ...step, changed: stepFiles(id, step.seq, whole, steps).length > 0 }));
  };
  /** Why a thread has no steps to show one by one. */
  const noStepsWhy = (id: string): string =>
    live(events.get(id) ?? []).some((event) => event.kind.type === "user_message") ? NO_RECORDS : NO_STEPS_YET;

  /**
   * A thread's first message settles where it works. Its own copy takes a
   * moment to make, as on a big project.
   */
  const decideWhereItWorks = async (id: string) => {
    const { meta } = threads.get(id)!;
    if ((events.get(id) ?? []).length > 0 || (meta.isolation ?? "auto") === "folder" || meta.workspace) return;
    const othersAtWork = [...threads.values()].some(
      (other) =>
        other.meta.id !== id &&
        other.meta.project_dir === meta.project_dir &&
        !other.meta.workspace &&
        (other.meta.status === "running" || other.meta.status === "waiting_approval"),
    );
    if (meta.project_dir === NOTES || (meta.isolation !== "copy" && !othersAtWork)) {
      update(id, (thread) => (thread.meta.isolation = "folder"));
      return;
    }
    await pause(2600);
    update(id, (thread) => {
      thread.meta.isolation = "copy";
      thread.meta.workspace = copyOf(id, meta.project_dir, `octet/new-thread-${id.slice(-8)}`);
    });
  };

  /** The subscriptions elsewhere that are not signed in here. */
  const elsewhereNow = (): AccountElsewhere[] =>
    joinedAs === null ? [] : ELSEWHERE.filter((entry) => !accounts.some((account) => account.id === entry.account));

  let localDefaults: Defaults = {
    target: { provider: "claude", model: "opus", effort: "high" },
    account: "a1",
    permission: "ask",
    profile: null,
    isolation: "auto",
  };

  const request = async (req: Request): Promise<Response> => {
    if (req === "account_list") return { accounts };
    const viaBrowser = OLD ? null : browsing.request(req, "here");
    if (viaBrowser !== null) return viaBrowser;
    const viaComputer = OLD ? null : handleComputerRequest(req, "here");
    if (viaComputer !== null) return viaComputer;
    if (typeof req !== "string" && !OLD) {
      if ("accounts_elsewhere" in req) {
        await pause(120);
        return { accounts_elsewhere: elsewhereNow() };
      }
      if ("project_clone" in req) {
        const { address, account } = req.project_clone;
        // owner/name alone is a repository on the account's GitHub.
        const short = /^[A-Za-z0-9_-]+\/[A-Za-z0-9._-]+$/.test(address.trim());
        if (short && (account === undefined || account === null)) throw new Error(GITHUB_NEEDS_ACCOUNT);
        if (account !== undefined && account !== null) githubAccount(account);
        const whole = short ? `https://github.com/${address.trim()}.git` : address;
        return pretendClone(tell, "C:\\Users\\sam\\Projects", "\\", { ...req.project_clone, address: whole });
      }
      if ("project_clone_cancel" in req) return cloneCancel(req.project_clone_cancel.id);
      if ("project_origin" in req) return { project_origin: originOf(req.project_origin.cwd) };
      if ("folders" in req) {
        const raw = req.folders.path;
        const path = raw == null || raw === "" ? "C:\\Users\\sam\\Projects" : raw.replace(/[\\/]+$/, "");
        const key = path.toLowerCase();
        const folders: FolderEntry[] =
          key === "c:\\users\\sam\\projects"
            ? [
                { name: "billing-api", git: true },
                { name: "project-notes", git: true },
                { name: "shop-site", git: true },
              ]
            : key === "c:\\users\\sam\\documents"
              ? [
                  { name: "meeting-notes", git: false },
                  { name: "project-notes", git: false },
                ]
              : [];
        const cut = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
        const parent = cut > 2 ? path.slice(0, cut) : cut === 2 ? `${path.slice(0, 2)}\\` : null;
        return { folders: { path, parent, roots: ["C:\\"], folders } };
      }
      if ("project_pack" in req) {
        const cwd = req.project_pack.cwd;
        const name = folderName(cwd);
        const id = `pk${++packSeq}${Math.random().toString(36).slice(2, 8)}`;
        const entry = { dropped: false, timers: [] as ReturnType<typeof setTimeout>[] };
        activePacks.set(id, entry);
        const shouldFail = packFailsNext;
        packFailsNext = false;
        const stepMs = 60;
        entry.timers.push(
          setTimeout(() => {
            if (!entry.dropped) tell({ project_pack_said: { id, text: "Taking the files as they are now…" } });
          }, stepMs),
          setTimeout(() => {
            if (!entry.dropped) tell({ project_pack_said: { id, text: "Packing…" } });
          }, stepMs * 2),
          setTimeout(() => {
            if (entry.dropped) return;
            activePacks.delete(id);
            if (name.toLowerCase().includes("missing")) {
              tell({ project_pack_done: { id, error: `The folder ${cwd} is not there.` } });
              return;
            }
            if (shouldFail) {
              tell({ project_pack_done: { id, error: `Octet could not pack ${name}: unable to index file 'locked.db' adding files failed` } });
              return;
            }
            readyPacks.add(id);
            tell({ project_pack_done: { id, about: { name, git: true, branch: "main", size: 3_400_000 } } });
          }, stepMs * 3),
        );
        return { project_pack: { id } };
      }
      if ("project_pack_drop" in req) {
        const { id } = req.project_pack_drop;
        const active = activePacks.get(id);
        if (active !== undefined) {
          active.dropped = true;
          for (const timer of active.timers) clearTimeout(timer);
          activePacks.delete(id);
        }
        readyPacks.delete(id);
        return "ok";
      }
      if ("thread_adopt" in req) return adopt(req.thread_adopt, "here");
      // The link's own three: for completeness, the way the engine answers them.
      if ("shared_list" in req) {
        return {
          shared_list: {
            items: [
              { kind: "skill", name: "plain-words", hash: "3f1c9a" },
              { kind: "skill", name: "video-notes", hash: "", unfit: "Its folder is larger than a shared skill may be (1 MB)." },
            ],
          },
        };
      }
      if ("shared_get" in req) {
        return { shared: { items: req.shared_get.keys.map((key) => (key.name === "plain-words" ? { ...key, content: { text: "Explain without jargon." } } : { ...key })) } };
      }
      if ("shared_apply" in req) {
        if (settings.connect !== "everything") throw new Error("Other devices may not change anything on this computer.");
        return { shared_applied: { failed: [] } };
      }
      if ("attachment_put" in req) {
        const { id, name, last } = req.attachment_put;
        return { attachment_put: { path: last ? `${SAVED}\\${id.slice(-8)}-${name}` : null } };
      }
      if ("attachment_get" in req) throw new Error("Only another computer fetches files that way; this one shows its own.");
    }
    if (req === "defaults") {
      return { defaults: { ...localDefaults } };
    }
    if (req === "profile_list") return { profiles };
    if (req === "settings") return { settings };
    if (req === "house_rules") return { text: { text: ownRules ?? BUILT_IN_RULES } };
    if (req === "automations") {
      if (OLD) throw new Error(OLD_ENGINE);
      await pause(150);
      return { automations };
    }
    if ("automation_put" in req) {
      if (OLD) throw new Error(OLD_ENGINE);
      const given = req.automation_put.automation;
      await pause(300);
      const refusal = automationRefusal(given);
      if (refusal !== null) throw new Error(refusal);
      const before = automations.find((entry) => entry.id === given.id);
      const saved: Automation = {
        ...given,
        id: given.id === "" ? `au${Date.now()}` : given.id,
        last_run: before?.last_run ?? null,
        last_thread: before?.last_thread ?? null,
        next_run: given.enabled
          ? given.schedule.kind === "every" && before?.last_run
            ? nextRun(given.schedule, new Date(before.last_run))
            : nextRun(given.schedule, new Date())
          : null,
      };
      automations = before ? automations.map((entry) => (entry.id === saved.id ? saved : entry)) : [...automations, saved];
      tellAutomations();
      return { automations };
    }
    if ("automation_remove" in req) {
      if (OLD) throw new Error(OLD_ENGINE);
      automations = automations.filter((entry) => entry.id !== req.automation_remove.id);
      tellAutomations();
      return { automations };
    }
    if ("automation_run" in req) {
      if (OLD) throw new Error(OLD_ENGINE);
      const automation = automations.find((entry) => entry.id === req.automation_run.id);
      if (!automation) throw new Error("There is no such automation any more.");
      const last = automation.last_thread ? threads.get(automation.last_thread) : undefined;
      if (last?.meta.status === "running") throw new Error("Its last run is still working. Wait until that has finished.");
      return { thread: runAutomation(automation) };
    }
    if ("mark_read" in req) {
      if (OLD) throw new Error(OLD_ENGINE);
      const { thread: id, unread } = req.mark_read;
      if (threads.has(id)) update(id, (now) => (now.meta.unread = unread === true));
      return "ok";
    }
    if ("thread_list" in req) {
      // (An engine without the AI's questions has no thread that waits for one.)
      const listed = capable(QUESTIONS) ? [...threads.values()] : [...threads.values()].filter((entry) => !ASKING_THREADS.has(entry.meta.id));
      return { threads: [...listed, ...(req.thread_list.include_archived ? archived.values() : [])] };
    }
    if ("provider_versions" in req) {
      if (!capable("provider_updates")) throw new Error("unknown variant `provider_versions`");
      // (An engine from before `provider_install` leaves out what it did not find.)
      const found = [...programs.values()].map(programNow);
      return { provider_versions: { found: capable(PROVIDER_INSTALL) ? found : listedWithout(found) } };
    }
    if ("provider_install" in req) {
      if (!capable(PROVIDER_INSTALL)) throw new Error("unknown variant `provider_install`");
      return installer.install(req.provider_install.provider);
    }
    if ("provider_install_cancel" in req) {
      if (!capable(PROVIDER_INSTALL)) throw new Error("unknown variant `provider_install_cancel`");
      return installer.cancel(req.provider_install_cancel.provider);
    }
    if ("provider_update" in req) {
      if (!capable("provider_updates")) throw new Error("unknown variant `provider_update`");
      const known = programs.get(req.provider_update.provider);
      if (known === undefined || known.installed === null) throw new Error("Octet has not found that program on this computer.");
      if (known.busy === true) throw new Error("It is being updated already.");
      const now = programNow(known);
      if (now.in_use !== undefined && now.in_use !== null) throw new Error(now.in_use);
      if (known.update === null || known.update === undefined) {
        throw new Error("Octet knows no way to update it as it is installed here. Update it the way you installed it.");
      }
      updateProgram(known);
      return "ok";
    }
    if ("octet_update_check" in req) {
      if (!capable("self_update")) throw new Error("unknown variant `octet_update_check`");
      if (req.octet_update_check.now && selfUpdateError !== null) throw new Error(selfUpdateError);
      if (req.octet_update_check.now) {
        localSelfUpdate = { ...localSelfUpdate, checked_at: new Date().toISOString(), error: null };
        tell({ octet_update: { ...localSelfUpdate } });
      }
      return { octet_update: { ...localSelfUpdate } };
    }
    if ("octet_update" in req) {
      if (!capable("self_update")) throw new Error("unknown variant `octet_update`");
      if (selfUpdateError !== null) throw new Error(selfUpdateError);
      const nextVer = localSelfUpdate.installed ?? localSelfUpdate.available;
      if (nextVer === null || nextVer === undefined) {
        localSelfUpdate = { ...localSelfUpdate, phase: "idle", error: null, checked_at: new Date().toISOString() };
        tell({ octet_update: { ...localSelfUpdate } });
        return { octet_update: { ...localSelfUpdate } };
      }
      localSelfUpdate = {
        ...localSelfUpdate,
        available: nextVer,
        installed: nextVer,
        phase: "restarting",
        error: null,
        checked_at: new Date().toISOString(),
      };
      tell({ octet_update: { ...localSelfUpdate } });
      return { octet_update: { ...localSelfUpdate } };
    }
    if ("pull_requests" in req) {
      if (!capable("pull_requests")) throw new Error("unknown variant `pull_requests`");
      const found = [...new Set(req.pull_requests.threads)].filter((id) => threads.has(id));
      return { pull_requests: { found: found.map(gitOf) } };
    }
    if ("pull_request_details" in req) {
      if (!capable("pr_extras")) throw new Error("unknown variant `pull_request_details`");
      const pr = gitOf(req.pull_request_details.thread).pull_request;
      if (!pr) throw new Error("No pull request found for this thread's branch.");
      return {
        pull_request_details: {
          number: pr.number,
          checks: [
            {
              name: "test-suite",
              state: "FAILURE",
              bucket: "fail",
              link: `https://github.com/octet-demo/project/actions/runs/500123/job/1`,
              workflow: "CI",
              run_id: "500123",
            },
            {
              name: "lint",
              state: "SUCCESS",
              bucket: "pass",
              link: `https://github.com/octet-demo/project/actions/runs/500123/job/2`,
              workflow: "CI",
              run_id: "500123",
            },
          ],
          comments: [
            {
              id: "mock-c1",
              author: "reviewer",
              body: "Please add a test for the edge case.",
              path: "src/lib.rs",
              line: 42,
              created_at: "2026-12-15T10:00:00Z",
              url: `${pr.url}#discussion_r1`,
            },
          ],
        },
      };
    }
    if ("pull_request_rerun_failed" in req) {
      if (!capable("pr_extras")) throw new Error("unknown variant `pull_request_rerun_failed`");
      const ids = [...new Set(req.pull_request_rerun_failed.run_ids)];
      if (ids.length === 0) throw new Error("No failed workflow runs to re-run.");
      return { pull_request_rerun: { count: ids.length } };
    }
    if ("pr_check_log" in req) {
      if (!capable("pr_check_logs")) throw new Error("unknown variant `pr_check_log`");
      return {
        pr_check_log: {
          log: `Run #${req.pr_check_log.run_id} failed:\nError: assertion failed at src/lib.rs:42\n`,
          truncated: false,
        },
      };
    }
    if ("catalog" in req) return { catalog };
    if ("thread_subscribe" in req) {
      const id = req.thread_subscribe.thread;
      watched.add(id);
      // Opening a thread is looking at it.
      if (threads.get(id)?.meta.unread === true) {
        const looked = structuredClone(threads.get(id)!);
        looked.meta.unread = false;
        threads.set(id, looked);
        tell({ thread: looked });
      }
      // (An engine without the AI's questions never sent those events.)
      const asked = (event: OctetEvent) => event.kind.type === "question_request" || event.kind.type === "question_resolved";
      return {
        subscribed: {
          thread: anyThread(id)!,
          events: (events.get(id) ?? []).filter(
            (event) => (event.seq ?? 0) >= req.thread_subscribe.from_seq && (capable(QUESTIONS) || !asked(event)),
          ),
        },
      };
    }
    if ("thread_create" in req) {
      const id = `t${Date.now()}`;
      const where = startedIn(id, req.thread_create.project_dir, CHATS, "\\");
      const created = thread(id, "New thread", where.project_dir, "idle", 0, {
        target: req.thread_create.target ?? localDefaults.target,
        account: req.thread_create.account ?? localDefaults.account,
        permission: req.thread_create.permission ?? localDefaults.permission,
        profile: req.thread_create.profile ?? localDefaults.profile,
        isolation: req.thread_create.isolation ?? localDefaults.isolation ?? "auto",
        ...where,
      });
      if (req.thread_create.permission != null) localDefaults = { ...localDefaults, permission: req.thread_create.permission };
      if (!where.no_project && req.thread_create.isolation != null) {
        localDefaults = { ...localDefaults, isolation: req.thread_create.isolation };
      }
      if (req.thread_create.profile !== undefined && req.thread_create.profile !== null) {
        localDefaults = { ...localDefaults, profile: req.thread_create.profile };
      } else if (req.thread_create.target !== undefined && req.thread_create.target !== null) {
        localDefaults = { ...localDefaults, target: req.thread_create.target, profile: null };
      }
      if (req.thread_create.account !== undefined) localDefaults = { ...localDefaults, account: req.thread_create.account };
      created.usage = null;
      threads.set(id, created);
      tell({ thread: created });
      return { thread: created };
    }
    if ("send" in req) {
      const { thread: id, text } = req.send;
      const snapshot = threads.get(id)!;
      // While its project is merged, a thread with a copy takes no message (`project_merge`).
      const merging = capable(PROJECT_MERGE) ? copyProject(snapshot) : undefined;
      if (merging !== undefined && projectsMerging.has(merging)) throw new Error("This project is being merged. Send it again in a moment.");
      // An engine from before attachments does not see the field at all.
      const attachments = OLD ? [] : attachmentsFor(req.send.attachments);
      const withFiles = attachments.length > 0 ? { attachments } : {};
      // While the thread's subscription account is signed out, hold the message in the queue.
      const threadAccount =
        (snapshot.meta.account != null ? accounts.find((entry) => entry.id === snapshot.meta.account) : undefined) ??
        accounts.find((entry) => entry.provider === snapshot.meta.target.provider && entry.kind === "subscription");
      const signedOut =
        snapshot.meta.waiting?.reason === "signed_out" ||
        (threadAccount !== undefined && threadAccount.kind === "subscription" && threadAccount.signed_out === true);
      if (signedOut) {
        update(id, (thread) => {
          if (thread.meta.waiting?.reason !== "signed_out") {
            const name = SUBSCRIPTIONS.find((p) => p.id === thread.meta.target.provider)?.name ?? thread.meta.target.provider;
            const label = threadAccount?.label ?? accountLabel(id);
            thread.meta.waiting = {
              reason: "signed_out",
              until: null,
              since: new Date().toISOString(),
              attempt: 0,
              message: `Signed out of ${name} (${label}). Sign in again to carry on.`,
            };
          }
          thread.queue.push({ id: Date.now(), text, queued_at: new Date().toISOString(), ...withFiles });
          thread.queue_held = true;
        });
        return "ok";
      }
      // A message of the person's ends a wait to carry on, and starts the count again.
      endWait(id, null);
      if (snapshot.meta.status === "running" || snapshot.meta.status === "waiting_approval") {
        update(id, (thread) => thread.queue.push({ id: Date.now(), text, queued_at: new Date().toISOString(), ...withFiles }));
      } else if (snapshot.queue_held === true && snapshot.queue.length > 0) {
        // A new message lets a held queue go on: what was queued goes first, this one after it.
        update(id, (thread) => thread.queue.push({ id: Date.now(), text, queued_at: new Date().toISOString(), ...withFiles }));
        releaseQueue(id);
      } else {
        await decideWhereItWorks(id);
        if (snapshot.meta.title === "New thread") update(id, (thread) => (thread.meta.title = text.slice(0, 48)));
        const said = (events.get(id) ?? []).length;
        emit(id, { type: "user_message", text, ...withFiles });
        // The files are recorded first, where the project is in git.
        if (snapshot.meta.project_dir !== NOTES && snapshot.meta.no_project !== true) emit(id, { type: "checkpoint", commit: "0c0ffee", message_seq: said });
        answer(id);
      }
      return "ok";
    }
    if ("steer" in req) {
      const { thread: id, queue_id, text } = req.steer;
      const queued = threads.get(id)!.queue.find((message) => message.id === queue_id);
      const attachments = queued?.attachments ?? (OLD ? [] : attachmentsFor(req.steer.attachments));
      update(id, (thread) => (thread.queue = thread.queue.filter((message) => message.id !== queue_id)));
      emit(id, {
        type: "user_message",
        text: text ?? queued?.text ?? "",
        steer: true,
        ...(attachments.length > 0 ? { attachments } : {}),
      });
      return "ok";
    }
    if ("dequeue" in req) {
      update(req.dequeue.thread, (thread) => {
        thread.queue = thread.queue.filter((message) => message.id !== req.dequeue.queue_id);
      });
      return "ok";
    }
    if ("resume_queue" in req) {
      if (!capable("queue_held")) throw new Error("unknown variant `resume_queue`");
      if (threads.get(req.resume_queue.thread)?.queue_held !== true) {
        throw new Error("Nothing in this thread's queue is being held back.");
      }
      releaseQueue(req.resume_queue.thread);
      return "ok";
    }
    if ("edit_queued" in req) {
      if (!capable("queue_edit")) throw new Error("unknown variant `edit_queued`");
      const { thread: id, queue_id, text } = req.edit_queued;
      if (text.trim() === "") throw new Error("There is nothing to send.");
      await pause(150);
      if (refusesEdit || !threads.get(id)?.queue.some((message) => message.id === queue_id)) {
        throw new Error("That message has already been sent, so it can no longer be changed.");
      }
      update(id, (thread) => {
        thread.queue = thread.queue.map((message) => (message.id === queue_id ? { ...message, text, prompt: null } : message));
      });
      return "ok";
    }
    if ("interrupt" in req) {
      if (threads.get(req.interrupt.thread)?.meta.waiting != null) {
        endWait(req.interrupt.thread, "You stopped the thread, so Octet will not carry on by itself.");
        return "ok";
      }
      // (The AI's open questions close without an answer first: `emit`, `questions`.)
      emit(req.interrupt.thread, { type: "turn_completed", stop: "interrupted" });
      const stopped = update(req.interrupt.thread, (thread) => {
        thread.meta.status = "idle";
        // What was queued waits for the user after a stop (capability `queue_held`).
        if (thread.queue.length > 0 && capable("queue_held")) thread.queue_held = true;
      });
      const project = capable(PROJECT_MERGE) ? copyProject(stopped) : undefined;
      if (project !== undefined) tellWork(project);
      return "ok";
    }
    if ("thread_force_stop" in req) {
      if (threads.get(req.thread_force_stop.thread)?.meta.waiting != null) {
        endWait(req.thread_force_stop.thread, "You force-stopped the thread, so Octet will not carry on by itself.");
      }
      emit(req.thread_force_stop.thread, { type: "turn_completed", stop: "interrupted" });
      const stopped = update(req.thread_force_stop.thread, (thread) => {
        thread.meta.status = "idle";
        thread.meta.last_stop = "interrupted";
        thread.meta.asks_question = false;
        if (thread.queue.length > 0 && capable("queue_held")) thread.queue_held = true;
      });
      const project = capable(PROJECT_MERGE) ? copyProject(stopped) : undefined;
      if (project !== undefined) tellWork(project);
      return "ok";
    }
    if ("set_wait_auto_continue" in req) {
      if (!carriesOn) throw new Error("unknown variant `set_wait_auto_continue`");
      const { thread: id, auto_continue } = req.set_wait_auto_continue;
      const waiting = threads.get(id)?.meta.waiting;
      if (waiting == null) throw new Error("This thread is not waiting to carry on.");
      if (waiting.reason === "signed_out") {
        throw new Error("Sign in again first, then Octet will carry on.");
      }
      await pause(50);
      update(id, (now) => {
        if (now.meta.waiting != null) now.meta.waiting = { ...now.meta.waiting, auto_continue };
      });
      if (!auto_continue) {
        stopTimer(id);
      } else if (waiting.until != null) {
        const delay = Date.parse(waiting.until) - Date.now();
        if (delay <= 0) {
          carryOnNow(id);
        } else {
          stopTimer(id);
          const since = waiting.since;
          carryTimers.set(
            id,
            setTimeout(() => {
              const current = threads.get(id)?.meta.waiting;
              if (current?.since === since && current.auto_continue !== false) carryOnNow(id);
            }, delay),
          );
        }
      }
      return "ok";
    }
    if ("continue_now" in req || "cancel_wait" in req) {
      if (!carriesOn) throw new Error("unknown variant `continue_now`");
      const id = "continue_now" in req ? req.continue_now.thread : req.cancel_wait.thread;
      const waiting = threads.get(id)?.meta.waiting;
      if (waiting == null) throw new Error("This thread is not waiting to carry on.");
      await pause(300);
      if ("cancel_wait" in req) {
        endWait(id, "Octet will not carry on by itself: the wait was cancelled.");
        return "ok";
      }
      if (waiting.reason === "signed_out") {
        throw new Error("Sign in again first, then Octet will carry on.");
      }
      if (refusesContinue) {
        const until = waiting.until ? ` until ${clockOf(new Date(waiting.until))}` : "";
        throw new Error(`Octet cannot carry on yet: the account “${accountLabel(id)}” is still out of usage${until}.`);
      }
      carryOnNow(id);
      return "ok";
    }
    if ("answer" in req) {
      if (!capable(QUESTIONS)) throw new Error("unknown variant `answer`");
      const { thread: id, question_id, answers, dismissed } = req.answer;
      const open = openQuestionsOf(id).find((asked) => asked.id === question_id);
      if (open === undefined || closedElsewhere.has(`${id}/${question_id}`)) throw new Error(QUESTION_NOT_OPEN);
      if (!dismissed) answersChecked(open.questions, answers);
      await pause(200);
      emit(id, { type: "question_resolved", id: question_id, answers: dismissed ? [] : answers, dismissed });
      // The AI goes on once nothing more waits for an answer (told "no answer was given" after the ×).
      if (openQuestionsOf(id).length === 0) answer(id);
      return "ok";
    }
    if ("approve" in req) {
      const { thread: id, approval_id, decision } = req.approve;
      emit(id, { type: "approval_resolved", id: approval_id, decision });
      // A use of a project's server: run (or not), and its result handed to the AI.
      const use = serverUses.get(approval_id);
      if (use !== undefined && use.thread === id) {
        serverUses.delete(approval_id);
        emit(
          id,
          decision === "deny"
            ? { type: "tool_result", id: use.call, output: "The user said no.", is_error: true }
            : { type: "tool_result", id: use.call, output: MOCK_SERVER_RAN },
        );
      }
      // A command with a secret: run (or not), what it printed cleaned, and handed to the AI.
      const withSecret = secretUses.get(approval_id);
      if (withSecret !== undefined && withSecret.thread === id) {
        secretUses.delete(approval_id);
        emit(
          id,
          decision === "deny"
            ? { type: "tool_result", id: withSecret.call, output: "The person said no.", is_error: true }
            : { type: "tool_result", id: withSecret.call, output: MOCK_SECRET_RAN },
        );
      }
      if (decision === "deny") {
        emit(id, { type: "turn_completed", stop: "completed" });
        update(id, (thread) => (thread.meta.status = "idle"));
      } else {
        answer(id);
      }
      return "ok";
    }
    if ("set_target" in req) {
      localDefaults = { ...localDefaults, target: req.set_target.target, profile: null };
      update(req.set_target.thread, (thread) => {
        thread.meta.target = req.set_target.target;
        thread.meta.profile = null;
      });
      return "ok";
    }
    if ("set_profile" in req) {
      localDefaults = { ...localDefaults, profile: req.set_profile.profile };
      update(req.set_profile.thread, (thread) => (thread.meta.profile = req.set_profile.profile));
      return "ok";
    }
    if ("set_account" in req) {
      localDefaults = { ...localDefaults, account: req.set_account.account };
      update(req.set_account.thread, (thread) => (thread.meta.account = req.set_account.account));
      return "ok";
    }
    if ("set_permission" in req) {
      localDefaults = { ...localDefaults, permission: req.set_permission.mode };
      update(req.set_permission.thread, (thread) => (thread.meta.permission = req.set_permission.mode));
      return "ok";
    }
    if ("rename" in req) {
      update(req.rename.thread, (thread) => (thread.meta.title = req.rename.title));
      return "ok";
    }
    if ("archive" in req) {
      const id = req.archive.thread;
      if (req.archive.archived) {
        update(id, (thread) => (thread.meta.archived = true));
        const moved = threads.get(id);
        if (moved !== undefined) {
          archived.set(id, moved);
          threads.delete(id);
          return { thread: structuredClone(moved) };
        }
      } else {
        const back = archived.get(id) ?? threads.get(id);
        if (back !== undefined) {
          back.meta.archived = false;
          back.meta.updated_at = new Date().toISOString();
          archived.delete(id);
          threads.set(id, back);
          tell({ thread: structuredClone(back) });
          return { thread: structuredClone(back) };
        }
      }
      return "ok";
    }
    // Deleting a thread (`thread_delete`): "Why are invoices sent twice?" (t4) has a copy of
    // its project nobody else uses; "Ideas for the team offsite" (t10) has files in its own folder.
    if ("thread_extra_dirs_set" in req) {
      const { thread: id, dirs } = req.thread_extra_dirs_set;
      const found = threads.get(id);
      if (found === undefined) throw new Error(NO_SUCH_THREAD);
      if (found.meta.archived || found.meta.read_only || found.meta.parent !== null) {
        throw new Error("Extra context folders cannot be changed on this thread.");
      }
      found.meta.extra_dirs = [...dirs];
      found.meta.updated_at = new Date().toISOString();
      const copy = structuredClone(found);
      tell({ thread: copy });
      return { thread: copy };
    }
    if ("project_extra_dirs_set" in req) {
      const { project_dir: projectDir, dirs } = req.project_extra_dirs_set;
      const map = { ...(settings.project_extra_dirs ?? {}) };
      if (dirs.length === 0) delete map[projectDir];
      else map[projectDir] = [...dirs];
      settings = { ...settings, project_extra_dirs: map };
      const copy = structuredClone(settings);
      tell({ settings: copy });
      return { settings: copy };
    }
    if ("thread_move_project" in req && capable("project_relocate")) {
      const { thread: id, project_dir: projectDir } = req.thread_move_project;
      const found = anyThread(id);
      if (found === undefined) throw new Error(NO_SUCH_THREAD);
      if (found.meta.archived) {
        throw new Error("This thread is archived. Unarchive it before moving it to another project.");
      }
      if (
        found.meta.status === "running" ||
        found.meta.status === "waiting_approval"
      ) {
        throw new Error("Wait for this thread to finish before moving it to another project.");
      }
      if (found.meta.parent !== null) {
        throw new Error("A sub-agent thread cannot be moved to another project.");
      }
      if (found.meta.side_of != null) {
        throw new Error("A side question thread cannot be moved to another project.");
      }
      if (found.meta.workspace !== null) {
        throw new Error(
          "This thread has its own git copy of its project. Merge or remove its changes first, or start a new thread in the other project.",
        );
      }
      const nextDir = projectDir.replace(/[\\/]+$/, "");
      if (found.meta.no_project !== true && projectKey(found.meta.project_dir) === projectKey(nextDir)) {
        return { thread: structuredClone(found) };
      }
      found.meta.project_dir = nextDir;
      found.meta.no_project = false;
      found.meta.updated_at = new Date().toISOString();
      const copy = structuredClone(found);
      tell({ thread: copy }, { projects: projectList() });
      return { thread: copy };
    }
    if ("thread_promote_worktree" in req && capable("promote_worktree")) {
      const { thread: id } = req.thread_promote_worktree;
      const found = anyThread(id);
      if (found === undefined) throw new Error(NO_SUCH_THREAD);
      if (found.meta.archived) {
        throw new Error("This thread is archived. Unarchive it before moving it to its own copy.");
      }
      if (found.meta.no_project === true) {
        throw new Error("A thread without a project folder always works in its own folder.");
      }
      if (found.meta.parent !== null) {
        throw new Error("A sub-agent works where the thread that started it works.");
      }
      if (found.meta.side_of != null) {
        throw new Error("A side question thread cannot be moved to its own copy.");
      }
      if (found.meta.workspace !== null) {
        throw new Error("This thread already has its own copy of the project.");
      }
      if (found.meta.status === "running" || found.meta.status === "waiting_approval") {
        throw new Error("Wait until the AI has finished, or stop it first.");
      }
      const slug = found.meta.id.slice(-8);
      found.meta.isolation = "copy";
      found.meta.workspace = {
        path: `${found.meta.project_dir}/.worktrees/${slug}`,
        root: `${found.meta.project_dir}/.worktrees/${slug}`,
        branch: `octet/${slug}`,
        base: "HEAD",
        repo: found.meta.project_dir,
      };
      found.meta.updated_at = new Date().toISOString();
      const copy = structuredClone(found);
      tell({ thread: copy });
      return { thread: copy };
    }
    if ("project_relocate" in req && capable("project_relocate")) {
      const fromKey = projectKey(req.project_relocate.from);
      const nextDir = req.project_relocate.to.replace(/[\\/]+$/, "");
      const toKey = projectKey(nextDir);
      if (fromKey === toKey) throw new Error("Choose a different folder to point this project to.");
      const matching = allThreads().filter(
        (thread) => thread.meta.no_project !== true && projectKey(thread.meta.project_dir) === fromKey,
      );
      for (const thread of matching) {
        if (
          thread.meta.status === "running" ||
          thread.meta.status === "waiting_approval"
        ) {
          throw new Error("Wait for all threads in this project to finish before pointing it to a moved folder.");
        }
      }
      const recordIdx = projectRecords.findIndex((kept) => projectKey(kept.dir) === fromKey);
      if (matching.length === 0 && recordIdx < 0) {
        throw new Error("No project was found at that folder.");
      }
      const notices: Notification[] = [];
      for (const thread of matching) {
        thread.meta.project_dir = nextDir;
        thread.meta.updated_at = new Date().toISOString();
        notices.push({ thread: structuredClone(thread) });
      }
      const keptRecord = recordIdx >= 0 ? projectRecords[recordIdx] : undefined;
      if (keptRecord !== undefined) {
        projectRecords[recordIdx] = { ...keptRecord, dir: nextDir };
      }
      notices.push({ projects: projectList() });
      tell(...notices);
      return { project_relocated: { moved: matching.length } };
    }
    if ("thread_draft_set" in req && capable("draft_sync")) {
      const { thread: id, text, updated_at } = req.thread_draft_set;
      const found = anyThread(id);
      if (found === undefined) throw new Error(NO_SUCH_THREAD);
      const nextDraft = text.length > 0 ? { text, updated_at } : null;
      const existingTs = found.draft ? Date.parse(found.draft.updated_at) : -Infinity;
      const incomingTs = Date.parse(updated_at);
      if (Number.isFinite(existingTs) && Number.isFinite(incomingTs) && existingTs > incomingTs) {
        return { thread_draft: { thread: id, draft: found.draft ?? null } };
      }
      found.draft = nextDraft;
      tell({ thread_draft: { thread: id, draft: nextDraft } });
      return { thread_draft: { thread: id, draft: nextDraft } };
    }
    if ("thread_delete_look" in req && capable(THREAD_DELETE)) {
      const id = req.thread_delete_look.thread;
      const known = anyThread(id);
      if (known === undefined) throw new Error(NO_SUCH_THREAD);
      await pause(80);
      const root = known.meta.workspace?.root ?? null;
      const others = [...threads.values(), ...archived.values()].filter((other) => other.meta.id !== id && other.meta.parent !== id);
      return {
        thread_delete_look: {
          files: known.meta.no_project === true ? (CHAT_FILES[id] ?? 0) : 0,
          worktree_alone: root !== null && !others.some((other) => other.meta.workspace?.root === root),
        },
      };
    }
    if ("thread_delete" in req && capable(THREAD_DELETE)) {
      const id = req.thread_delete.thread;
      const known = anyThread(id);
      if (known === undefined) throw new Error(NO_SUCH_THREAD);
      if (refusesDelete) throw new Error("The thread's folder is open in another program.");
      await pause(150);
      // A working thread is stopped first.
      if (threads.has(id) && (known.meta.status === "running" || known.meta.status === "waiting_approval")) {
        emit(id, { type: "turn_completed", stop: "interrupted" });
      }
      // Its sub-agents' threads go with it.
      const gone = [id];
      for (let at = 0; at < gone.length; at++) {
        for (const other of [...threads.values(), ...archived.values()]) {
          if (other.meta.parent === gone[at] && !gone.includes(other.meta.id)) gone.push(other.meta.id);
        }
      }
      for (const thread of gone) {
        threads.delete(thread);
        archived.delete(thread);
        delete CHAT_FILES[thread];
      }
      tell(...gone.map((thread): Notification => ({ thread_deleted: { thread } })));
      return "ok";
    }
    // The projects (`project_pages`), as the engine keeps them.
    if ("project_list" in req && capable(PROJECT_PAGES)) {
      await pause(60);
      return { projects: projectList() };
    }
    if ("project_set" in req && capable(PROJECT_PAGES)) {
      const { dir, name, pinned, check } = req.project_set;
      const key = projectFolder(dir);
      if (projectsRemoving.has(key)) throw new Error(PROJECT_BEING_REMOVED);
      const tidy = name === undefined || name === null ? undefined : name.trim();
      if (tidy !== undefined && [...tidy].length > 80) throw new Error("A project's name can be at most 80 characters.");
      const checked = check === undefined || check === null || !capable(PROJECT_MERGE) ? undefined : check.trim();
      if (checked !== undefined && [...checked].length > 500) throw new Error("A project's check command can be at most 500 characters.");
      await pause(60);
      let record = projectRecords.find((kept) => projectKey(kept.dir) === key);
      const before = JSON.stringify(record ?? null);
      if (record === undefined) {
        const own = allThreads().find((thread) => projectOf(thread) === key);
        record = { dir: own?.meta.project_dir ?? dir.replace(/[\\/]+$/, ""), pinned: false };
        projectRecords.push(record);
      }
      if (tidy !== undefined) record.name = tidy === "" ? null : tidy;
      if (pinned !== undefined && pinned !== null) record.pinned = pinned;
      if (checked !== undefined) record.check = checked === "" ? null : checked;
      const listed = projectList();
      if (JSON.stringify(record) !== before) tell({ projects: listed });
      return { projects: listed };
    }
    if ("project_remove" in req && capable(PROJECT_PAGES)) {
      // (With `files` the pretend engine takes the project away as without: it has no files to delete,
      // unless `octetMock.filesKept` says the folder could not be deleted: then the project stays.)
      const key = projectFolder(req.project_remove.dir);
      const keepsFolder = req.project_remove.files === true && capable(PROJECT_FILES) && filesKeptNext;
      filesKeptNext = false;
      if (projectsRemoving.has(key)) throw new Error(PROJECT_BEING_REMOVED);
      projectsRemoving.add(key);
      try {
        await pause(300);
        // Every thread of the folder, archived ones too, with its sub-agents.
        const gone = allThreads().filter((thread) => projectOf(thread) === key).map((thread) => thread.meta.id);
        for (let at = 0; at < gone.length; at++) {
          for (const other of allThreads()) {
            if (other.meta.parent === gone[at] && !gone.includes(other.meta.id)) gone.push(other.meta.id);
          }
        }
        for (const thread of gone) {
          threads.delete(thread);
          archived.delete(thread);
        }
        const at = projectRecords.findIndex((kept) => projectKey(kept.dir) === key);
        if (keepsFolder) {
          // Its threads are gone; the project stays, and the windows are told why.
          if (at < 0) projectRecords.push({ dir: req.project_remove.dir.replace(/[\\/]+$/, ""), pinned: false });
          const listed = projectList();
          const error = `Octet could not delete all of ${req.project_remove.dir}: The process cannot access the file because it is being used by another process. The project is still listed, so you can try again.`;
          tell(...gone.map((thread): Notification => ({ thread_deleted: { thread } })), { project_files_kept: { dir: req.project_remove.dir, error } }, {
            projects: listed,
          });
          return { projects: listed };
        }
        if (at >= 0) projectRecords.splice(at, 1);
        // Its servers go with it, and their keys (`project_servers`).
        const serversGone = servers.filter((server) => projectKey(server.project) === key);
        for (const server of serversGone) {
          servers.splice(servers.indexOf(server), 1);
          serverKeys.delete(server.id);
        }
        const first = serversGone[0];
        if (first !== undefined) tellServers(first.project);
        const listed = projectList();
        tell(...gone.map((thread): Notification => ({ thread_deleted: { thread } })), { projects: listed });
        return { projects: listed };
      } finally {
        projectsRemoving.delete(key);
      }
    }
    // Merging a project's threads together (`project_merge`), as the engine does.
    if ("project_work" in req && capable(PROJECT_MERGE)) {
      const key = projectFolder(req.project_work.dir);
      await pause(250);
      return { project_work: projectWork(key) };
    }
    if ("thread_update" in req && capable(PROJECT_MERGE)) {
      const snapshot = anyThread(req.thread_update.thread);
      if (!snapshot) throw new Error(NO_SUCH_THREAD);
      if (busyThread(snapshot)) throw new Error("Wait until the AI has finished, or stop it first.");
      const key = copyProject(snapshot);
      if (key === undefined) throw new Error("This thread works in the project folder itself, so there is nothing to bring in.");
      if (projectsMerging.has(key)) throw new Error("This project is being merged already.");
      const branch = PROJECT_BRANCHES[key]?.branch ?? "main";
      const work = mergeWork(snapshot.meta.id);
      if (work.uncommitted) throw new Error("Commit this thread's changes first, then bring in the project's.");
      await pause(700);
      if (work.behind === 0) return { done: { text: `Already has everything from ${branch}.` } };
      if (work.clashes.length > 0) {
        if (!req.thread_update.leave_open) {
          throw new Error(`These files were changed both here and in ${branch}: ${fileList(work.clashes)}. Nothing was changed.`);
        }
        work.combining = [...work.clashes];
        work.uncommitted = true;
        tellWork(key);
        return { clash: { files: [...work.clashes] } };
      }
      const brought = work.behind;
      work.ahead += 1;
      work.behind = 0;
      tellWork(key);
      return { done: { text: `Brought in ${commitCount(brought)} from ${branch}.` } };
    }
    if ("thread_update_undo" in req && capable(PROJECT_MERGE)) {
      const snapshot = anyThread(req.thread_update_undo.thread);
      if (!snapshot) throw new Error(NO_SUCH_THREAD);
      if (busyThread(snapshot)) throw new Error("Wait until the AI has finished, or stop it first.");
      const work = MERGE_WORK[snapshot.meta.id];
      if (!snapshot.meta.workspace || !work || work.combining === null) throw new Error("Nothing is being combined in this thread's copy.");
      await pause(400);
      work.combining = null;
      work.uncommitted = false;
      tellWork(copyProject(snapshot)!);
      return { done: { text: "Undone: the copy is as it was before." } };
    }
    if ("project_merge_all" in req && capable(PROJECT_MERGE)) {
      const key = projectFolder(req.project_merge_all.dir);
      const kept = PROJECT_BRANCHES[key];
      if (kept === undefined || missingFolders.has(key)) {
        throw new Error("This project is not a git repository, so Octet cannot show or save changes here.");
      }
      if (kept.branch === null) throw new Error("The project folder is not on a branch. Put it on one (for example main) and try again.");
      if (kept.uncommitted > 0) {
        throw new Error("The project folder has changes that are not committed. Commit or put them away first, then try again.");
      }
      if (projectsMerging.has(key)) throw new Error("This project is being merged already.");
      const copies = copiesOf(key);
      const chosen = req.project_merge_all.threads ?? null;
      const order: string[] = chosen ? [...new Set(chosen)] : copies.map((thread) => thread.meta.id).reverse();
      const merged: MergedAll = { merged: [], skipped: [], stopped: null, left: [], check: null };
      projectsMerging.add(key);
      try {
        for (const id of order) {
          if (merged.stopped) {
            merged.left.push(id);
            continue;
          }
          const thread = copies.find((copy) => copy.meta.id === id);
          if (!thread) {
            merged.skipped.push({ thread: id, why: "is not a thread of this project with a copy of its own" });
            continue;
          }
          const work = mergeWork(id);
          if (work.ahead === 0 && !work.uncommitted) {
            if (chosen) merged.skipped.push({ thread: id, why: "has nothing to merge" });
            continue;
          }
          if (busyThread(thread)) {
            merged.skipped.push({ thread: id, why: "is still working" });
            continue;
          }
          if (work.combining !== null) {
            merged.skipped.push({ thread: id, why: "is in the middle of combining" });
            continue;
          }
          await pause(500);
          if (work.uncommitted) {
            work.uncommitted = false;
            work.ahead += 1;
          }
          // What was merged before it changed the same files.
          const later = clashesLater.get(id);
          if (later !== undefined && merged.merged.length > 0) {
            clashesLater.delete(id);
            work.clashes = [...later];
            work.behind = Math.max(work.behind, 1);
          }
          if (work.behind > 0 && work.clashes.length > 0) {
            const why = `These files were changed both in this thread and in ${kept.branch}: ${fileList(work.clashes)}. Bring the project's work into the thread first (Update), then merge.`;
            merged.stopped = { thread: id, files: [...work.clashes], why };
            continue;
          }
          // The thread's commits and the merge's own.
          kept.to_push = (kept.to_push ?? 0) + work.ahead + 1;
          branchMoved(key, id, work.ahead + 1);
          work.ahead = 0;
          work.behind = 0;
          merged.merged.push(id);
        }
        const check = projectRecords.find((record) => projectKey(record.dir) === key)?.check;
        if (merged.merged.length > 0 && merged.stopped === null && check) {
          await pause(1500);
          merged.check = checkFails
            ? {
                ok: false,
                said: " FAIL  src/invoices/render.test.ts > renders the customer's name\nAssertionError: expected 'Sam' to be 'Sam Lee'\n\n Test Files  1 failed | 11 passed (12)\n      Tests  1 failed | 47 passed (48)",
              }
            : { ok: true, said: "Test Files  12 passed (12)\n     Tests  48 passed (48)" };
        }
      } finally {
        projectsMerging.delete(key);
      }
      tellWork(key);
      return { merged_all: merged };
    }
    // A project's servers (`project_servers`), as an engine on Windows does.
    if ("servers" in req && capable(SERVERS_OF_PROJECTS)) {
      const key = projectFolder(req.servers.project);
      serversAsked = true;
      await pause(120);
      return { servers: serversIn(key) };
    }
    if ("server_add" in req && capable(SERVERS_OF_PROJECTS)) {
      const added = req.server_add;
      const key = projectFolder(added.project);
      serverFields(added);
      if (serverNameTaken(key, added.name)) throw new Error(`This project already has a server called ${added.name.trim()}.`);
      if (added.make && added.locked) throw new Error(SERVER_MADE_LOCKED);
      if (added.make && serverKeysLocked) throw new Error(NEEDS_PASSPHRASE);
      if (!added.make && (added.id === undefined || added.key === undefined)) throw new Error("Say where the key is kept: `id`.");
      if (!added.make && !serverKeys.has(added.id!)) throw new Error("The key of this server is not in this computer's key store. Remove the server and add it again.");
      await pause(added.make ? 400 : 150);
      const name = added.name.trim();
      const server: ServerInfo = {
        id: added.make ? `srv-${Math.random().toString(36).slice(2, 10)}` : added.id!,
        project: added.project,
        name,
        host: added.host.trim(),
        port: added.port ?? 22,
        user: added.user.trim(),
        note: (added.note ?? "").trim(),
        key: added.key ?? pretendKey(name, `SHA256:${Math.random().toString(36).slice(2).padEnd(43, "x").slice(0, 43)}`),
        locked: added.make ? false : added.locked === true,
        rule: added.rule ?? "ask",
        unlocked: !(added.locked === true) || added.make,
      };
      // A locked key added by the program's own command is opened right after, with the passphrase typed there.
      if (server.locked) server.unlocked = false;
      // (A key the engine made is kept without a passphrase.)
      if (added.make) serverKeys.set(server.id, "");
      servers.push(server);
      tellServers(server.project);
      return { server: { ...server } };
    }
    if ("server_set" in req && capable(SERVERS_OF_PROJECTS)) {
      const { id, name, host, port, user, note, rule } = req.server_set;
      const server = serverOf(id);
      serverFields({ name, host, user, note, port });
      if (name !== undefined && serverNameTaken(projectKey(server.project), name, id)) {
        throw new Error(`This project already has a server called ${name.trim()}.`);
      }
      await pause(120);
      const moved =
        (host !== undefined && host.trim() !== server.host) ||
        (port !== undefined && port !== server.port) ||
        (user !== undefined && user.trim() !== server.user);
      if (name !== undefined) server.name = name.trim();
      if (host !== undefined) server.host = host.trim();
      if (port !== undefined) server.port = port;
      if (user !== undefined) server.user = user.trim();
      if (note !== undefined) server.note = note.trim();
      if (rule !== undefined) server.rule = rule as ServerRule;
      if (moved) {
        // Another place: the identity it was pinned to means nothing.
        delete server.host_key;
        delete server.host_key_changed;
      }
      tellServers(server.project);
      return { server: { ...server } };
    }
    if ("server_remove" in req && capable(SERVERS_OF_PROJECTS)) {
      const gone = serverOf(req.server_remove.id);
      await pause(150);
      servers.splice(servers.indexOf(gone), 1);
      serverKeys.delete(gone.id);
      tellServers(gone.project);
      return "ok";
    }
    if ("server_lock" in req && capable(SERVERS_OF_PROJECTS)) {
      const server = serverOf(req.server_lock.id);
      if (server.locked && server.unlocked) {
        server.unlocked = false;
        tellServers(server.project);
      }
      return { server: { ...server } };
    }
    if ("server_unlock" in req && capable(SERVERS_OF_PROJECTS)) {
      const server = serverOf(req.server_unlock.id);
      if (!server.locked || server.unlocked) return { server: { ...server } };
      if (Date.now() < serverWaitUntil) throw new Error(SERVER_WAIT);
      await pause(600);
      if (req.server_unlock.passphrase !== (serverKeys.get(server.id) ?? MOCK_SERVER_PASSPHRASE)) {
        serverWrong += 1;
        if (serverWrong >= 5) {
          serverWrong = 0;
          serverWaitUntil = Date.now() + 60_000;
        }
        throw new Error(SERVER_WRONG);
      }
      serverWrong = 0;
      serverWaitUntil = 0;
      server.unlocked = true;
      tellServers(server.project);
      return { server: { ...server } };
    }
    if ("server_forget_host" in req && capable(SERVERS_OF_PROJECTS)) {
      const server = serverOf(req.server_forget_host.id);
      await pause(100);
      delete server.host_key;
      delete server.host_key_changed;
      tellServers(server.project);
      return { server: { ...server } };
    }
    // This computer's secrets (`secrets`), as an engine does: never a value in an answer.
    if ("secrets" in req && capable(SECRETS_KEPT)) {
      secretsAsked = true;
      await pause(100);
      return { secrets: secretsListed() };
    }
    if ("secret_add" in req && capable(SECRETS_KEPT)) {
      const { name, note, rule, value } = req.secret_add;
      const named = name.trim();
      if (!/^[a-z0-9][a-z0-9-]{0,62}$/.test(named)) {
        throw new Error("A secret's name is 1 to 63 lower-case letters, digits and dashes, starting with a letter or digit.");
      }
      const tidied = secretNoteTidied(note ?? "");
      secretValueChecked(value);
      if (secretList.some((secret) => secret.name === named)) throw new Error(`There is already a secret called ${named}.`);
      secretsWritable();
      await pause(250);
      secretValues.set(named, value);
      secretList.push({ name: named, note: tidied, rule: rule ?? "ask", changed: new Date().toISOString() });
      tellSecrets();
      return { secrets: secretsListed() };
    }
    if ("secret_set" in req && capable(SECRETS_KEPT)) {
      const secret = secretNamed(req.secret_set.name.trim());
      secretValueChecked(req.secret_set.value);
      secretsWritable();
      await pause(250);
      secretValues.set(secret.name, req.secret_set.value);
      secret.changed = new Date().toISOString();
      tellSecrets();
      return { secrets: secretsListed() };
    }
    if ("secret_change" in req && capable(SECRETS_KEPT)) {
      const { name, note, rule } = req.secret_change;
      const secret = secretNamed(name);
      const tidied = note === undefined ? undefined : secretNoteTidied(note);
      // Loosening needs the passphrase where there is one: that goes by `secret_ask_once`.
      if (rule === "thread" && secret.rule === "ask" && secretsPassphraseKept !== "") throw new Error(SECRET_ASK_ONCE_NEEDS);
      await pause(100);
      if (tidied !== undefined) secret.note = tidied;
      if (rule !== undefined) secret.rule = rule;
      tellSecrets();
      return { secrets: secretsListed() };
    }
    if ("secret_ask_once" in req && capable(SECRETS_KEPT)) {
      const secret = secretNamed(req.secret_ask_once.name);
      if (secretsPassphraseKept !== "") {
        await pause(600);
        // (Counted toward the five-wrong wait, as unlocking is; the lock stays as it was.)
        secretsPassphraseRight(req.secret_ask_once.passphrase);
      }
      secret.rule = "thread";
      tellSecrets();
      return { secrets: secretsListed() };
    }
    if ("secret_remove" in req && capable(SECRETS_KEPT)) {
      const secret = secretNamed(req.secret_remove.name);
      await pause(150);
      secretList = secretList.filter((kept) => kept !== secret);
      secretValues.delete(secret.name);
      tellSecrets();
      return { secrets: secretsListed() };
    }
    if ("secret_lock" in req && capable(SECRETS_KEPT)) {
      if (secretsOpen) {
        secretsOpen = false;
        tellSecrets();
      }
      return { secrets: secretsListed() };
    }
    if ("secret_unlock" in req && capable(SECRETS_KEPT)) {
      if (secretsPassphraseKept === "" || secretsOpen) return { secrets: secretsListed() };
      await pause(600);
      secretsPassphraseRight(req.secret_unlock.passphrase);
      secretsOpen = true;
      tellSecrets();
      return { secrets: secretsListed() };
    }
    if ("secret_passphrase" in req && capable(SECRETS_KEPT)) {
      const old = req.secret_passphrase.old ?? "";
      const next = req.secret_passphrase.new ?? "";
      if (secretsPassphraseKept === "") {
        if (next === "") throw new Error(SECRET_NONE_TO_REMOVE);
        if (next.length < 8) throw new Error("A passphrase needs at least 8 characters.");
        await pause(600);
        // Set: every value sealed with it; typed just now, the lock is open.
        secretsPassphraseKept = next;
        secretsOpen = true;
        tellSecrets();
        return { secrets: secretsListed() };
      }
      if (old === "") throw new Error(SECRET_OLD_NEEDED);
      if (next !== "") {
        if (next.length < 8) throw new Error("A passphrase needs at least 8 characters.");
        await pause(600);
        secretsPassphraseRight(old);
        secretsPassphraseKept = next;
        secretsOpen = true;
        tellSecrets();
        return { secrets: secretsListed() };
      }
      if (secretsOnFiles) throw new Error(SECRET_KEEPS_LOCK);
      await pause(600);
      secretsPassphraseRight(old);
      secretsPassphraseKept = "";
      secretsOpen = false;
      tellSecrets();
      return { secrets: secretsListed() };
    }
    // GitHub accounts and a project's repository (`github_accounts`), as the engine does.
    if ("github_accounts" in req && capable(GITHUB)) {
      githubAsked = true;
      await pause(120);
      return { github_accounts: githubAccounts.map((account) => ({ ...account })) };
    }
    if ("github_logins" in req && capable(GITHUB)) {
      await pause(200);
      return { github_logins: GITHUB_LOGINS.map((login) => ({ ...login })) };
    }
    if ("github_account_add" in req && capable(GITHUB)) {
      const { id, label, host, login, kind } = req.github_account_add;
      const name = label.trim();
      if (name === "") throw new Error("A GitHub account needs a name.");
      const on = (host ?? "github.com").trim().toLowerCase() || "github.com";
      if (githubAccounts.some((other) => other.id !== id && other.label.toLowerCase() === name.toLowerCase())) {
        throw new Error(`There is already a GitHub account called ${name}.`);
      }
      await pause(500);
      let found: string;
      if (kind === "gh") {
        const wanted = (login ?? "").trim();
        if (wanted === "") throw new Error("Say which of gh's logins to add.");
        if (!GITHUB_LOGINS.some((known) => known.host === on && known.login.toLowerCase() === wanted.toLowerCase())) {
          throw new Error(`The gh program on this computer has no login ${wanted} on ${on}.`);
        }
        found = wanted;
      } else {
        // (The program put the token in the key store; GitHub says whose it is.)
        found = "sam-builds";
      }
      const added: GithubAccount = { id, label: name, host: on, login: found, kind, usable: true };
      const at = githubAccounts.findIndex((account) => account.id === id);
      if (at >= 0) githubAccounts[at] = added;
      else githubAccounts.push(added);
      tellGithub();
      return { github_account: { ...added } };
    }
    if ("github_account_remove" in req && capable(GITHUB)) {
      const gone = githubAccount(req.github_account_remove.id);
      await pause(150);
      githubAccounts.splice(githubAccounts.indexOf(gone), 1);
      let named = false;
      for (const github of Object.values(githubProjects)) {
        if (github.github_account === gone.id) {
          github.github_account = null;
          named = true;
        }
      }
      tellGithub();
      if (named) tell({ projects: projectList() });
      return "ok";
    }
    if ("github_repositories" in req && capable(GITHUB)) {
      const account = githubAccount(req.github_repositories.account);
      await pause(700);
      if (!account.usable) {
        throw new Error(`The GitHub account ${account.label} cannot be used now: The gh program on this computer has no login ${account.login} on ${account.host} any more.`);
      }
      const search = req.github_repositories.search?.trim().toLowerCase() ?? "";
      return { github_repositories: GITHUB_REPOS.filter((repo) => repo.name.toLowerCase().includes(search)).map((repo) => ({ ...repo })) };
    }
    if ("project_repository_set" in req && capable(GITHUB)) {
      const { dir, repository, host, account } = req.project_repository_set;
      const key = projectFolder(dir);
      if (PROJECT_BRANCHES[key] === undefined || missingFolders.has(key)) throw new Error(GITHUB_NOT_GIT);
      const named = account === undefined || account === null ? null : githubAccount(account);
      await pause(250);
      const now = githubProjects[key];
      let chosen: GithubRepository | null = now?.repository ?? null;
      if (repository !== undefined && repository !== null) {
        const [owner, name, more] = repository.trim().split("/");
        if (!owner || !name || more !== undefined) throw new Error("Name a repository as owner/name, with letters, digits, '-', '_' and '.' only.");
        const wanted = { host: (host ?? named?.host ?? "github.com").toLowerCase(), owner, name: name.replace(/\.git$/, "") };
        if (now !== undefined && (now.repository.owner !== wanted.owner || now.repository.name !== wanted.name)) {
          throw new Error(`This folder already points at ${now.repository.owner}/${now.repository.name}. Choose that one, or change the remote yourself.`);
        }
        if (now === undefined && PROJECT_BRANCHES[key]!.remote !== null) {
          throw new Error("This folder already has a remote that points at no repository on GitHub. Change the remote yourself first.");
        }
        chosen = wanted;
      }
      if (named !== null && chosen !== null && named.host !== chosen.host) {
        throw new Error(`The GitHub account ${named.label} is on ${named.host}, and this repository is on ${chosen.host}.`);
      }
      if (chosen === null) delete githubProjects[key];
      else githubProjects[key] = { repository: chosen, remote: "origin", github_account: named?.id ?? null };
      PROJECT_BRANCHES[key]!.remote ??= chosen === null ? null : "origin";
      if (!projectRecords.some((record) => projectKey(record.dir) === key)) projectRecords.push({ dir: dir.replace(/[\\/]+$/, ""), pinned: false });
      const listed = projectList();
      tell({ projects: listed });
      return { projects: listed };
    }
    if ("project_repository_create" in req && capable(GITHUB)) {
      const { dir, name, account } = req.project_repository_create;
      const key = projectFolder(dir);
      if (PROJECT_BRANCHES[key] === undefined || missingFolders.has(key)) throw new Error(GITHUB_NOT_GIT);
      const named = githubAccount(account);
      if (PROJECT_BRANCHES[key]!.remote !== null) {
        throw new Error("This folder already has a remote, so no new repository was made. Choose the repository it points at instead.");
      }
      if (!/^[A-Za-z0-9._-]+$/.test(name.trim())) throw new Error("A repository's name can have letters, digits, '-', '_' and '.' only.");
      await pause(900);
      githubProjects[key] = { repository: { host: named.host, owner: named.login, name: name.trim() }, remote: "origin", github_account: named.id };
      PROJECT_BRANCHES[key]!.remote = "origin";
      // (Kept as the engine keeps it: a recorded project, as by Connect.)
      if (!projectRecords.some((record) => projectKey(record.dir) === key)) projectRecords.push({ dir: dir.replace(/[\\/]+$/, ""), pinned: false });
      const listed = projectList();
      tell({ projects: listed });
      return { projects: listed };
    }
    if ("project_pull" in req && capable(GITHUB)) {
      const key = projectFolder(req.project_pull.dir);
      const kept = PROJECT_BRANCHES[key];
      if (kept === undefined || missingFolders.has(key)) throw new Error("This project is not a git repository, so Octet cannot show or save changes here.");
      if (kept.remote === null) throw new Error("This folder's branch follows no branch on a remote, so there is nothing to bring in.");
      if (kept.uncommitted > 0) throw new Error("This folder has changes that are not committed. Commit them first, then bring in the new work.");
      const coming = toPull[key] ?? 0;
      if (coming > 0 && (kept.to_push ?? 0) > 0) {
        throw new Error("This folder and GitHub both have new work. Push or merge yours first, or combine them yourself.");
      }
      await pause(900);
      const from = githubProjects[key] === undefined ? kept.remote : "GitHub";
      toPull[key] = 0;
      tellWork(key);
      return { done: { text: coming === 0 ? `Nothing new on ${from} to bring in.` : `Brought in ${commitCount(coming)} from ${from}.` } };
    }
    if ("project_push" in req && capable(PROJECT_MERGE)) {
      const key = projectFolder(req.project_push.dir);
      const kept = PROJECT_BRANCHES[key];
      if (kept === undefined || missingFolders.has(key)) {
        throw new Error("This project is not a git repository, so Octet cannot show or save changes here.");
      }
      if (kept.branch === null) throw new Error("The project folder is not on a branch. Put it on one (for example main) and try again.");
      if (projectsMerging.has(key)) throw new Error("This project is being merged already.");
      if (kept.remote === null) throw new Error("This project has no repository to push to yet.");
      await pause(1200);
      const sent = kept.to_push ?? 0;
      kept.to_push = 0;
      tellWork(key);
      return { done: { text: sent === 0 ? `Pushed ${kept.branch}: no new commits.` : `Pushed ${kept.branch}: ${commitCount(sent)}.` } };
    }
    if ("usage_check" in req && capable(USAGE_CHECK)) {
      // As the engine: an unknown account, or one named that its program can
      // never be asked for, is refused at once; a paused one is skipped and
      // the list comes back as it was.
      const one = req.usage_check.account ?? undefined;
      if (one !== undefined) {
        const named = accounts.find((account) => account.id === one);
        if (named === undefined) throw new Error("There is no such account.");
        if (named.usage_check !== true) {
          const program = catalog.find((entry) => entry.provider === named.provider)?.name ?? named.provider;
          throw new Error(`${program} only reports its limits while a thread runs.`);
        }
      }
      // The AI programs take a moment to answer.
      await pause(typeof usageCheckWait === "number" ? usageCheckWait : 400);
      if (usageCheckWait === "fail") throw new Error("The usage could not be checked.");
      const at = new Date().toISOString();
      accounts = accounts.map((account) => {
        if (!(account.usage_check === true && !account.paused && (one === undefined || account.id === one))) return account;
        if (usageCheckWait === "signed_out") {
          if (account.kind !== "subscription") return account;
          const { usage_check_failed: _failed, ...rest } = account;
          return { ...rest, signed_out: true };
        }
        if (usageCheckWait === "no_answer") {
          return { ...account, usage_check_failed: true };
        }
        const { signed_out: _out, usage_check_failed: _failed, ...rest } = account;
        return account.kind === "api_key"
          ? { ...rest, spend: freshSpend(rest), usage_checked_at: at }
          : { ...rest, usage: freshReading(rest), usage_checked_at: at };
      });
      tell({ accounts });
      return { accounts };
    }
    if ("account_pause" in req) {
      accounts = accounts.map((account) =>
        account.id === req.account_pause.account ? { ...account, paused: req.account_pause.paused } : account,
      );
      tell({ accounts });
      return "ok";
    }
    if ("account_rename" in req) {
      accounts = accounts.map((account) =>
        account.id === req.account_rename.account ? { ...account, label: req.account_rename.label } : account,
      );
      tell({ accounts });
      return "ok";
    }
    if ("account_remove" in req) {
      accounts = accounts.filter((account) => account.id !== req.account_remove.account);
      tell({ accounts });
      return "ok";
    }
    if ("profile_put" in req) {
      profiles = [...profiles.filter((profile) => profile.alias !== req.profile_put.profile.alias), req.profile_put.profile];
      tell({ profiles });
      return "ok";
    }
    if ("profile_remove" in req) {
      profiles = profiles.filter((profile) => profile.alias !== req.profile_remove.alias);
      tell({ profiles });
      return "ok";
    }
    if ("set_settings" in req) {
      const looked = settings.provider_updates !== false;
      const computerWas = `${settings.computer_use}:${settings.computer_use_remote}:${settings.computer_use_mode}`;
      settings = req.set_settings.settings;
      tell({ settings });
      // Switched on or off: what is newest is told again (nothing, while off).
      if (looked !== (settings.provider_updates !== false) && capable("provider_updates")) {
        tell(...[...programs.values()].map((known) => ({ provider_version: programNow(known) })));
      }
      const computerNow = `${settings.computer_use}:${settings.computer_use_remote}:${settings.computer_use_mode}`;
      if (computerWas !== computerNow && capable("computer_use")) {
        computerSettingsChanged("here");
      }
      return "ok";
    }
    if ("set_isolation" in req) {
      const { thread: id, isolation } = req.set_isolation;
      if ((events.get(id) ?? []).length > 0) {
        throw new Error("Where a thread works can only be changed before its first message.");
      }
      const snap = threads.get(id);
      if (snap !== undefined && !snap.meta.no_project) localDefaults = { ...localDefaults, isolation };
      return { thread: update(id, (thread) => (thread.meta.isolation = isolation)) };
    }
    if ("rewind_points" in req) return { rewind_points: pointsOf(req.rewind_points.thread) };
    if ("rewind" in req) {
      const { thread: id, seq, files } = req.rewind;
      const snapshot = threads.get(id)!;
      if (snapshot.meta.parent !== null) {
        throw new Error("A sub-agent cannot go back by itself. Go back in the thread that started it.");
      }
      if (snapshot.meta.status === "running" || snapshot.meta.status === "waiting_approval") {
        throw new Error("Wait until the AI has finished, or stop it first.");
      }
      const point = pointsOf(id).find((known) => known.seq === seq);
      if (!point) throw new Error("That is not a message this thread can go back to.");
      // The answer comes first; how it went arrives as an event, as with the real engine.
      void pause(files ? 500 : 150).then(() =>
        refusesRewind
          ? emit(id, { type: "error", message: "The files could not be put back, so nothing was undone.", kind: "other", lasting: false })
          : emit(id, { type: "rewound", to_seq: seq, files: files && point.files === true }),
      );
      return "ok";
    }
    if ("fork" in req) {
      const { thread: id, seq = null } = req.fork;
      const source = threads.get(id)!;
      const busy = source.meta.status === "running" || source.meta.status === "waiting_approval";
      if (seq === null && busy) throw new Error("Wait until the AI has finished, or stop it first.");
      if (seq !== null && !pointsOf(id).some((known) => known.seq === seq)) {
        throw new Error("That is not a message this thread can be forked at.");
      }
      // The fork's own copy of the files takes a moment to make.
      // (A thread without a project: the fork gets an empty folder of its own, as its source has.)
      const own = source.meta.no_project === true;
      const inGit = source.meta.project_dir !== NOTES && !own;
      await pause(inGit ? 900 : 200);
      const forkId = `t${Date.now()}`;
      const title = `${source.meta.title} (fork)`;
      const fork = thread(forkId, title, own ? `${CHATS}\\${forkId}` : source.meta.project_dir, "idle", 0, {
        target: source.meta.target,
        account: source.meta.account,
        permission: source.meta.permission,
        profile: source.meta.profile,
        isolation: inGit ? "copy" : "folder",
        workspace: inGit ? copyOf(forkId, source.meta.project_dir, `octet/fork-${forkId.slice(-8)}`) : null,
        ...(own ? { no_project: true } : {}),
      });
      fork.usage = null;
      threads.set(forkId, fork);
      // What is left of the conversation before that point, without what
      // belongs to the source alone, and a line saying where it came from.
      const kept = live(events.get(id) ?? [])
        .filter((event) => seq === null || (event.seq ?? 0) < seq)
        .map((event) => event.kind)
        .filter((kind) => kind.type !== "checkpoint" && kind.type !== "backend_session" && kind.type !== "rate_limit");
      log(forkId, ...kept, { type: "info", text: `Forked from “${source.meta.title}”.` });
      tell({ thread: fork });
      return { thread: fork };
    }
    if ("thread_side_create" in req) {
      const { thread: id, target = null, account = null, profile = null } = req.thread_side_create;
      const source = threads.get(id);
      if (!source) throw new Error("There is no such thread.");
      if (source.meta.archived) throw new Error("This thread is archived. Unarchive it before opening a side question.");
      if (source.meta.side_of != null) throw new Error("Cannot open a side question from another side question.");
      const sideId = `side-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
      const kept = live(events.get(id) ?? [])
        .map((event) => event.kind)
        .filter((kind) => kind.type !== "checkpoint" && kind.type !== "backend_session" && kind.type !== "rate_limit");
      const side = thread(sideId, `Side question: ${source.meta.title}`, source.meta.project_dir, "idle", 0, {
        target: target ?? source.meta.target,
        account: target ? (account ?? null) : (account ?? source.meta.account),
        permission: source.meta.permission,
        profile: target ? null : (profile ?? source.meta.profile),
        read_only: true,
        isolation: "folder",
        workspace: source.meta.workspace ?? null,
        side_of: source.meta.id,
        side_history_seq: kept.length,
        ...(source.meta.no_project === true ? { no_project: true } : {}),
      });
      side.usage = null;
      threads.set(sideId, side);
      if (kept.length > 0) log(sideId, ...kept);
      tell({ thread: side });
      return { thread: side };
    }
    if ("diff" in req) {
      const snapshot = reviewable(req.diff.thread, false);
      await pause(350);
      const whole = diffOf(snapshot);
      // An engine from before steps knows neither the question nor the list.
      if (!capable("step_changes")) {
        if (req.diff.from != null || req.diff.to != null) throw new Error("unknown field `from`");
        return { diff: whole };
      }
      const steps = stepsOf(snapshot.meta.id, whole);
      const listed = steps.length > 0 ? { steps } : { no_steps: noStepsWhy(snapshot.meta.id) };
      if (req.diff.from == null && req.diff.to == null) return { diff: { ...whole, ...listed } };
      if (steps.length === 0) throw new Error(noStepsWhy(snapshot.meta.id));
      const from = req.diff.from ?? steps[0]!.seq;
      const to = req.diff.to ?? steps[steps.length - 1]!.seq;
      const first = steps.findIndex((step) => step.seq === from);
      const last = steps.findIndex((step) => step.seq === to);
      if (first < 0 || last < 0) throw new Error(NOT_A_STEP);
      if (first > last) throw new Error("The first step shown has to come before the last one.");
      const paths = new Set(steps.slice(first, last + 1).flatMap((step) => stepFiles(snapshot.meta.id, step.seq, whole, steps)));
      const files = whole.files.filter((file) => paths.has(file.path));
      return { diff: { ...whole, files, patch: patchFor(whole.patch, [...paths]), truncated: whole.truncated && files.length > 0, from, to, steps } };
    }
    if ("commit" in req) {
      const snapshot = reviewable(req.commit.thread, true);
      if (req.commit.message.trim() === "") throw new Error("A commit needs a message.");
      const work = capable(PROJECT_MERGE) && snapshot.meta.workspace ? MERGE_WORK[snapshot.meta.id] : undefined;
      if (work?.combining && work.combining.length > 0) {
        throw new Error(`These files still have both versions in them: ${fileList(work.combining)}. Finish them (or undo the combining) first.`);
      }
      if (work?.uncommitted) {
        await pause(900);
        // A commit concludes a combining whose files are all finished.
        if (work.combining !== null) {
          work.combining = null;
          work.behind = 0;
        }
        work.uncommitted = false;
        work.ahead += 1;
        diffs.set(snapshot.meta.id, { ...diffOf(snapshot), uncommitted: false });
        tellWork(copyProject(snapshot)!);
        return { done: { text: "Committed as 3f9c2ab." } };
      }
      const diff = diffOf(snapshot);
      if (diff.uncommitted !== true) throw new Error("There is nothing new to commit.");
      await pause(900);
      diffs.set(snapshot.meta.id, { ...diff, uncommitted: false });
      return { done: { text: "Committed as 3f9c2ab." } };
    }
    if ("push" in req) {
      const snapshot = reviewable(req.push.thread, true);
      await pause(1400);
      const branch = snapshot.meta.workspace?.branch ?? "main";
      return { done: { text: `Pushed the branch ${branch} to the project's server.` } };
    }
    if ("pull_request" in req) {
      const snapshot = reviewable(req.pull_request.thread, true);
      await pause(1800);
      const project = snapshot.meta.project_dir.split("\\").pop() ?? "project";
      // As the engine: it looks again at once, and tells every window what it found.
      const id = snapshot.meta.id;
      GIT[id] = {
        branch: GIT[id]?.branch ?? snapshot.meta.workspace?.branch ?? "main",
        pull_request: pr(128, project, req.pull_request.title.trim() || snapshot.meta.title, "open"),
      };
      tell({ thread_git: gitOf(id) });
      return { done: { text: `Pull request opened: https://github.com/sam/${project}/pull/128` } };
    }
    if ("propose" in req) {
      if (OLD) throw new Error("unknown variant `propose`");
      const snapshot = threads.get(req.propose.thread)!;
      await pause(1100);
      const files = snapshot.meta.project_dir === NOTES || snapshot.meta.no_project === true ? [] : diffOf(snapshot).files;
      // As the engine: not a repository, nothing changed, the switch off, or no answer, and there is none.
      if (!suggests || settings.written_names === false || files.length === 0) return { proposed: { title: "", body: "" } };
      const first = files[0]!.path.split("/").pop() ?? files[0]!.path;
      const others = files.length - 1;
      const title = others > 0 ? `Update ${first} and ${others} more` : `Update ${first}`;
      const body =
        req.propose.what === "commit"
          ? files.slice(0, 5).map((file) => `- ${file.status === "added" ? "Add" : file.status === "deleted" ? "Remove" : "Change"} ${file.path}`).join("\n")
          : `Changes ${files.length === 1 ? "one file" : `${files.length} files`} for “${snapshot.meta.title}”.`;
      return { proposed: { title, body } };
    }
    if ("dictation_cleanup" in req) {
      if (!capable("voice_cleanup")) throw new Error("unknown variant `dictation_cleanup`");
      const raw = req.dictation_cleanup.text.trim();
      if (raw === "") return { text: { text: req.dictation_cleanup.text } };
      const cleaned = raw.charAt(0).toUpperCase() + raw.slice(1) + (/[.!?]$/.test(raw) ? "" : ".");
      return { text: { text: cleaned } };
    }
    if ("merge" in req) {
      const snapshot = reviewable(req.merge.thread, true);
      const copy = snapshot.meta.workspace;
      if (!copy) throw new Error("This thread works in the project folder, so there is nothing to merge.");
      const work = capable(PROJECT_MERGE) ? MERGE_WORK[snapshot.meta.id] : undefined;
      const key = copyProject(snapshot);
      if (work && key !== undefined) {
        if (projectsMerging.has(key)) throw new Error("This project is being merged already.");
        if (work.uncommitted) throw new Error("This thread's copy has changes that are not committed. Commit them first, then merge.");
        const branch = PROJECT_BRANCHES[key]?.branch ?? "main";
        if (work.behind > 0 && work.clashes.length > 0) {
          throw new Error(`This thread and ${branch} changed the same files: ${fileList(work.clashes)}. Bring the project's work into the thread first (Update), then merge.`);
        }
        await pause(1200);
        const kept = PROJECT_BRANCHES[key];
        if (kept) kept.to_push = (kept.to_push ?? 0) + work.ahead + 1;
        branchMoved(key, snapshot.meta.id, work.ahead + 1);
        work.ahead = 0;
        work.behind = 0;
        diffs.set(snapshot.meta.id, { ...diffOf(snapshot), uncommitted: false });
        tellWork(key);
        return { done: { text: `Merged ${copy.branch} into ${branch}.` } };
      }
      await pause(1200);
      diffs.set(snapshot.meta.id, { ...diffOf(snapshot), uncommitted: false });
      return { done: { text: `Merged the branch ${copy.branch} into your project folder.` } };
    }
    if ("agents" in req) return { agents: agentsFor(req.agents.project_dir, capable(LIBRARY_EDIT)) };
    if (capable(LIBRARY_EDIT)) {
      const removedBefore = JSON.stringify(settings.removed_builtins ?? {});
      const answer = libraryAnswer(req);
      if (answer !== undefined) {
        // What was removed is kept in the settings: every window hears of it.
        if (JSON.stringify(settings.removed_builtins ?? {}) !== removedBefore) tell({ settings });
        return answer;
      }
    }
    if ("set_house_rules" in req) {
      const text = req.set_house_rules.text ?? "";
      ownRules = text.trim() === "" ? null : text;
      return "ok";
    }
    if ("skills" in req) return { skills: skillsFor(req.skills.project_dir, capable(LIBRARY_EDIT)) };
    if ("commands" in req) {
      const edits = capable(LIBRARY_EDIT);
      const usable = skillsFor(req.commands.project_dir, edits)
        .filter((entry) => entry.enabled !== false)
        .map((entry): CommandInfo => ({ name: entry.name, description: entry.description, kind: "skill", source: entry.source }));
      return { commands: [...usable, ...commandsFor(req.commands.project_dir, edits)] };
    }
    if ("memory" in req) return { text: { text: memories.get(req.memory.project_dir) ?? "" } };
    if ("set_memory" in req) {
      memories.set(req.set_memory.project_dir, req.set_memory.text);
      return "ok";
    }
    if ("remember" in req) {
      const { project_dir, text } = req.remember;
      if (text.trim() === "") throw new Error("There is nothing to remember: write the note after /remember.");
      const before = memories.get(project_dir) ?? "";
      memories.set(project_dir, `${before}${before === "" || before.endsWith("\n") ? "" : "\n"}- ${text.trim()}\n`);
      return "ok";
    }
    if ("search" in req) {
      if (OLD) throw new Error(OLD_ENGINE);
      // Reading every conversation takes a moment.
      await pause(180);
      return { search_hits: searchAll(req.search.query, req.search.include_archived === true) };
    }
    if ("pin" in req) {
      if (OLD) throw new Error(OLD_ENGINE);
      const { thread: id, pinned } = req.pin;
      if (threads.get(id)?.meta.parent !== null) throw new Error("A sub-agent's thread cannot be pinned. Pin the thread that started it.");
      update(id, (thread) => (thread.meta.pinned = pinned));
      return "ok";
    }
    if ("thread_mute" in req) {
      if (OLD || !capable("alert_controls")) throw new Error(OLD_ENGINE);
      const { thread: id, muted } = req.thread_mute;
      if (threads.get(id)?.meta.parent !== null) throw new Error("A sub-agent's thread cannot be muted. Mute the thread that started it.");
      update(id, (thread) => (thread.meta.muted = muted));
      const snap = threads.get(id);
      if (!snap) throw new Error("There is no such thread.");
      return { thread: structuredClone(snap) };
    }
    if ("desktop_active" in req) {
      if (OLD || !capable("alert_controls")) throw new Error(OLD_ENGINE);
      return "ok";
    }
    if ("export" in req) {
      if (OLD) throw new Error(OLD_ENGINE);
      const snapshot = anyThread(req.export.thread);
      if (!snapshot) throw new Error("There is no such thread.");
      await pause(250);
      return { text: { text: markdownOf(snapshot) } };
    }
    if ("usage_history" in req) {
      if (OLD) throw new Error(OLD_ENGINE);
      await pause(300);
      return { usage_history: usageHistory(req.usage_history.days ?? 30) };
    }
    if ("importable" in req) {
      if (OLD) throw new Error(OLD_ENGINE);
      await pause(500);
      const source = req.importable.source ?? null;
      return {
        importable: IMPORTABLE.filter((chat) => source === null || chat.source === source).map(
          ({ said: _said, ...chat }) => chat,
        ),
      };
    }
    if ("import" in req) {
      if (OLD) throw new Error(OLD_ENGINE);
      const chat = IMPORTABLE.find((entry) => entry.source === req.import.source && entry.id === req.import.id);
      if (!chat) throw new Error("That chat is no longer there.");
      await pause(700);
      if (chat.project_dir === GONE) {
        throw new Error(`The project folder of this chat, ${GONE}, no longer exists, so it cannot be brought in.`);
      }
      const id = `t${Date.now()}`;
      const made = thread(id, chat.title, chat.project_dir ?? "C:\\Users\\sam", "idle", 0, { isolation: "auto" });
      made.usage = null;
      threads.set(id, made);
      const from = chat.source === "claude" ? "Claude Code" : "Codex";
      log(
        id,
        ...chat.said.flatMap(([asked, answered]): EventKind[] => [
          { type: "user_message", text: asked },
          { type: "assistant_message", text: answered },
        ]),
        { type: "info", text: `Brought in from ${from} (${chat.said.length * 2} messages). The next message continues it here.` },
      );
      tell({ thread: made });
      return { thread: made };
    }
    if ("mcp_servers" in req) {
      if (OLD) throw new Error(OLD_ENGINE);
      await pause(200);
      return { mcp_servers: serversFor(req.mcp_servers.project_dir) };
    }
    if ("mcp_test" in req) {
      if (OLD) throw new Error(OLD_ENGINE);
      const { name, project_dir } = req.mcp_test;
      const server = serversFor(project_dir).find((entry) => entry.name === name);
      if (!server) throw new Error(`There is no tool server called ${name}.`);
      if (server.needs_trust) throw new Error("This project's tool servers are not allowed yet, so it was not started.");
      // Starting the program and asking it takes a moment.
      await pause(1600);
      if (server.kind === "http") throw new Error("The tool server did not answer: the address refused the sign-in (401).");
      if (/missing|nope/.test(server.summary)) throw new Error(`The program could not be started: ${server.summary.split(" ")[0]} was not found.`);
      return { done: { text: "Works: 12 tools (create_issue, list_issues, get_pull_request, …)" } };
    }
    // Signing in: a pretend provider program. It "is approved in the
    // browser" after a while by itself; a pasted code `good` is taken at
    // once, one without a `#` is asked for again, any other is refused.
    if ("sign_in_start" in req) {
      if (OLD) throw new Error(OLD_ENGINE);
      const { provider, device } = req.sign_in_start;
      const againId = req.sign_in_start.again ?? null;
      const againAccount = againId === null ? undefined : accounts.find((account) => account.id === againId);
      if (againId !== null && againAccount === undefined) throw new Error("There is no such account.");
      if (provider === "antigravity") return antigravitySignIn(device === true, req.sign_in_start.code_free === true, againAccount);
      if (provider !== "claude" && provider !== "codex") {
        throw new Error(`Octet cannot sign in to ${provider} without a terminal yet. Use this instead: octet account add ${provider}`);
      }
      // The same subscription as on another computer: it gets that id here,
      // unless the person signs in as somebody else.
      const wanted = againId !== null ? null : (req.sign_in_start.account ?? null);
      const elsewhere = wanted === null ? undefined : ELSEWHERE.find((entry) => entry.account === wanted);
      if (wanted !== null && accounts.some((account) => account.id === wanted)) {
        throw new Error("That subscription is signed in on this computer already.");
      }
      const signedInAs = SIGNED_IN_AS[provider] ?? "sam@example.com";
      const sameOne = elsewhere !== undefined && elsewhere.identity === signedInAs;
      await pause(900);
      const id = `sign-in-${Date.now()}`;
      const step: SignInStep =
        provider === "claude"
          ? {
              id,
              provider,
              address: "https://claude.example/oauth/authorize?code=true&client_id=preview&redirect_uri=https%3A%2F%2Fclaude.example%2Fcode%2Fcallback&state=preview",
              local_address: device === true ? "https://claude.example/oauth/authorize?redirect_uri=http%3A%2F%2Flocalhost%3A59308" : null,
              opened: device !== true,
              wants_code: true,
            }
          : device === true
            ? { id, provider, address: "https://openai.example/codex/device", show_code: "NJ2W-3MV9V" }
            : { id, provider, local_address: "https://openai.example/oauth/authorize?redirect_uri=http%3A%2F%2F127.0.0.1%3A1455", opened: true };
      const resumeSignedOut = (account: Account) => {
        for (const snapshot of threads.values()) {
          if (snapshot.meta.archived || snapshot.meta.waiting?.reason !== "signed_out") continue;
          const matches =
            snapshot.meta.account === account.id ||
            (snapshot.meta.account == null && snapshot.meta.target.provider === account.provider);
          if (!matches) continue;
          const hasQueued = snapshot.queue.length > 0;
          update(snapshot.meta.id, (thread) => {
            thread.meta.waiting = null;
          });
          if (hasQueued) releaseQueue(snapshot.meta.id);
          else carryOnNow(snapshot.meta.id);
        }
      };
      const finish = () => {
        if (signIns.delete(id) === false) return;
        if (againAccount !== undefined) {
          const current = accounts.find((entry) => entry.id === againAccount.id) ?? againAccount;
          const { signed_out: _out, usage_check_failed: _failed, ...rest } = current;
          const account: Account = { ...rest };
          accounts = accounts.map((entry) => (entry.id === account.id ? account : entry));
          tell({ accounts }, { sign_in_done: { id, provider, account, note: null } });
          resumeSignedOut(account);
          return;
        }
        const account: Account = {
          id: sameOne ? elsewhere!.account : `a-${Date.now()}`,
          provider,
          kind: "subscription",
          label: req.sign_in_start.label ?? elsewhere?.label ?? "sam@example.com",
          identity: signedInAs,
          usage: [],
          exhausted_until: null,
          paused: false,
          created_at: new Date().toISOString(),
          base_url: null,
          ...(checksUsage(provider, "subscription") ? { usage_check: true } : {}),
        };
        accounts = [...accounts, account];
        const note =
          elsewhere !== undefined && !sameOne
            ? `You signed in as ${signedInAs}, not as ${elsewhere.identity} as on ${nameOf(elsewhere.devices[0] ?? MOCK_SERVER)}, so it was added as an account of its own.`
            : null;
        tell({ accounts }, { sign_in_done: { id, provider, account, note } });
        resumeSignedOut(account);
        if (elsewhere !== undefined) tell({ accounts_elsewhere: elsewhereNow() });
      };
      signIns.set(id, finish);
      // Nobody types a code in a preview: it goes through by itself.
      setTimeout(finish, device === true ? 12_000 : 8000);
      return { sign_in: step };
    }
    if ("sign_in_code" in req) {
      const { id, code } = req.sign_in_code;
      const finish = signIns.get(id);
      if (finish === undefined) throw new Error("That sign-in is no longer under way. Start it again.");
      await pause(700);
      if (id.startsWith("agy-")) {
        // Antigravity takes one code (or the page's whole address) and ends, whichever it was.
        signIns.delete(id);
        if (code === "good" || code.endsWith("code=good")) finish();
        else if (code === "nobody") {
          tell({
            sign_in_done: {
              id,
              provider: "antigravity",
              error: "Antigravity said the sign-in went through, but nobody is signed in to it on this computer, so no account was added.",
            },
          });
        } else {
          tell({
            sign_in_done: {
              id,
              provider: "antigravity",
              error: 'Antigravity did not finish signing in. It said: couldn\'t log in: token exchange failed: oauth2: "invalid_grant" "Malformed auth code."',
            },
          });
        }
        return "ok";
      }
      if (code === "good") finish();
      else if (!code.includes("#")) {
        tell({ sign_in_said: { id, provider: "claude", text: "That doesn't look like the full code. Copy all of it, including the # in the middle." } });
      } else {
        signIns.delete(id);
        tell({
          sign_in_done: {
            id,
            provider: "claude",
            error: "Claude Code did not finish signing in. It said: Couldn't log in: That code wasn't accepted. Sign in again to get a new code.",
          },
        });
      }
      return "ok";
    }
    if ("sign_in_cancel" in req) {
      signIns.delete(req.sign_in_cancel.id);
      return "ok";
    }
    // Terminals: a pretend shell that shows what is typed and answers a few words.
    if ("terminals" in req) {
      if (OLD) throw new Error(OLD_ENGINE);
      const of = req.terminals.thread ?? null;
      return {
        terminals: [...shells.values()]
          .filter((shell) => !shell.far && shell.signIn === undefined)
          .map((shell) => shell.info)
          .filter((info) => of === null || info.thread === of),
      };
    }
    if ("terminal_open" in req) {
      if (OLD) throw new Error(OLD_ENGINE);
      const far = serverThreads.has(req.terminal_open.thread);
      const thread = threads.get(req.terminal_open.thread) ?? serverThreads.get(req.terminal_open.thread);
      if (!thread) throw new Error("There is no such thread.");
      await pause(350);
      const info: TerminalInfo = {
        id: `term-${Date.now()}`,
        thread: thread.meta.id,
        cwd: thread.meta.workspace?.path ?? thread.meta.project_dir,
        shell: far ? "bash" : "PowerShell",
        cols: req.terminal_open.cols ?? 80,
        rows: req.terminal_open.rows ?? 24,
        started_at: new Date().toISOString(),
      };
      const shell: Shell = { info, kept: [], seq: 0, line: "", followed: false, far };
      shells.set(info.id, shell);
      shellPrints(shell, `\x1b[2mA pretend shell: this preview has no computer behind it.\x1b[0m\r\n\r\n${promptOf(shell)}`);
      shellsChanged(info.thread);
      return { terminal: info };
    }
    // A provider's own sign-in screen: a pretend `octet account add <provider> --terminal`.
    // `y` and Enter: it went through; anything else: it did not.
    if ("sign_in_terminal" in req) {
      if (!capable("sign_in_terminal")) throw new Error("unknown variant `sign_in_terminal`");
      const { provider } = req.sign_in_terminal;
      const info = SUBSCRIPTIONS.find((entry) => entry.id === provider);
      if (info === undefined) throw new Error(`Octet does not know a subscription called \`${provider}\`.`);
      // One per window: another one takes its place.
      for (const shell of [...shells.values()]) if (shell.signIn !== undefined) shells.delete(shell.info.id);
      await pause(350);
      const opened: TerminalInfo = {
        id: `sign-in-term-${Date.now()}`,
        thread: "",
        cwd: "C:\\Users\\sam",
        shell: `${info.name} sign-in`,
        cols: req.sign_in_terminal.cols ?? 80,
        rows: req.sign_in_terminal.rows ?? 24,
        started_at: new Date().toISOString(),
      };
      const shell: Shell = { info: opened, kept: [], seq: 0, line: "", followed: false, far: false, signIn: provider };
      shells.set(opened.id, shell);
      shellPrints(
        shell,
        (info.untried === true
          ? `Octet has not been tried with the real ${info.name} program yet. If something does not work, please report it.\r\n\r\n`
          : "") +
          `Signing in to ${info.name} with its own sign-in command. Follow what it says.\r\n\r\n` +
          `\x1b[2m(A pretend sign-in: this preview has no ${info.name} behind it.)\x1b[0m\r\n` +
          `Open this page to sign in: \x1b[4mhttps://${provider}.example/login?preview=1\x1b[0m\r\n\r\n` +
          "Signed in? Type y and press Enter (anything else: it did not work): ",
      );
      return { terminal: opened };
    }
    if ("terminal_attach" in req) {
      const shell = shells.get(req.terminal_attach.id);
      if (!shell) throw new Error("That terminal is not open any more.");
      shell.followed = true;
      return { terminal_attached: { terminal: shell.info, output: [...shell.kept], seq: shell.seq } };
    }
    if ("terminal_detach" in req) {
      const shell = shells.get(req.terminal_detach.id);
      if (shell) shell.followed = false;
      return "ok";
    }
    if ("terminal_input" in req) {
      const shell = shells.get(req.terminal_input.id);
      if (!shell) throw new Error("That terminal is not open any more.");
      if (shell.signIn !== undefined) {
        signInTyped(shell, shell.signIn, req.terminal_input.text);
        return "ok";
      }
      const prompt = promptOf(shell);
      for (const key of req.terminal_input.text) {
        if (key === "\r") {
          const typed = shell.line.trim();
          shell.line = "";
          if (typed === "exit") {
            shells.delete(shell.info.id);
            shellsChanged(shell.info.thread);
            return "ok";
          }
          let answer = "";
          if (typed === "git status") {
            answer = "On branch main\r\nnothing to commit, working tree clean\r\n";
          } else if (typed === "colors") {
            const codes = [31, 32, 33, 34, 35, 36, 37, 90, 91, 92, 93, 94, 95, 96, 97];
            answer = codes.map((code) => `\x1b[${code}m colour ${code} \x1b[0m`).join("") + "\r\n";
          } else if (typed !== "") {
            answer = `\x1b[31m${typed.split(" ")[0]}: this preview cannot run anything.\x1b[0m\r\n`;
          }
          shellPrints(shell, `\r\n${answer}${prompt}`);
        } else if (key === "\x7f") {
          if (shell.line !== "") {
            shell.line = shell.line.slice(0, -1);
            shellPrints(shell, "\b \b");
          }
        } else if (key === "\x03") {
          shell.line = "";
          shellPrints(shell, `^C\r\n${prompt}`);
        } else if (key >= " ") {
          shell.line += key;
          shellPrints(shell, key);
        }
      }
      return "ok";
    }
    if ("terminal_resize" in req) {
      const shell = shells.get(req.terminal_resize.id);
      if (shell) shell.info = { ...shell.info, cols: req.terminal_resize.cols, rows: req.terminal_resize.rows };
      return "ok";
    }
    if ("terminal_close" in req) {
      const shell = shells.get(req.terminal_close.id);
      if (!shell) throw new Error("That terminal is not open any more.");
      shells.delete(shell.info.id);
      // (A sign-in screen's program is stopped: it is told as its end.)
      if (shell.signIn !== undefined) tell({ terminal_ended: { id: shell.info.id, code: 1 } });
      else shellsChanged(shell.info.thread);
      return "ok";
    }
    if ("compact" in req) {
      const id = req.compact.thread;
      const snapshot = threads.get(id)!;
      if (snapshot.meta.status === "running" || snapshot.meta.status === "waiting_approval") {
        throw new Error("Wait until the AI has finished, or stop it first.");
      }
      update(id, (thread) => {
        thread.meta.status = "running";
        thread.meta.compacting_since = new Date().toISOString();
      });
      await pause(300);
      emit(id, {
        type: "compacted",
        summary: "Summarised the earlier conversation to carry on with less context.",
      });
      emit(id, { type: "info", text: COMPACTED_TEXT });
      // The fresh start carries only the recent part.
      update(id, (thread) => {
        thread.meta.status = "idle";
        thread.meta.compacting_since = null;
        if (thread.usage) thread.usage = { ...thread.usage, context_used: 18_000 };
      });
      return "ok";
    }
    if ("clear" in req) {
      if (!capable("clear")) throw new Error("unknown variant `clear`");
      const id = req.clear.thread;
      const snapshot = threads.get(id)!;
      if (refusesClear || snapshot.meta.status === "running" || snapshot.meta.status === "waiting_approval") {
        throw new Error("Wait until the AI has finished, or stop it first.");
      }
      await pause(200);
      emit(id, { type: "cleared" });
      emit(id, { type: "info", text: CLEARED_TEXT });
      // The context meter starts again with the new conversation.
      update(id, (thread) => (thread.usage = null));
      return "ok";
    }
    return "ok";
  };

  const localCapabilities = () =>
    OLD
      ? []
      : [
          ...["terminals", "request_ids", "sign_in", "stay_on", "voice", "connect", "shared", "accounts_elsewhere", "projects", "attachments", "adopt"],
          ...["browser", "browser_servers", "browser_kept", "browser_download", "guard"],
          ...(carriesOn ? ["carry_on", "wait_auto_continue"] : []),
          "written_texts",
          ...["step_changes", "queue_held", "queue_edit", "clear", "claude_keeps_memory", "codex_shared", "no_project", "sign_in_terminal", "sign_in_again", "thread_sign_in", "extra_dirs", "side_question", "project_relocate", "draft_sync", "force_stop", "pull_requests", "pr_extras", "provider_updates", "port_forward", "alert_controls", "automation_extras", "synced_app_settings", "hard_queue", "promote_worktree", "pr_check_logs", "voice_cleanup", "computer_use", "tool_search", THREAD_DELETE, LIBRARY_EDIT, USAGE_CHECK, "browser_more", PROVIDER_INSTALL, PROJECT_PAGES, PROJECT_FILES, PROJECT_MERGE, GITHUB, SERVERS_OF_PROJECTS, SECRETS_KEPT, QUESTIONS, "project_send", "self_update"].filter(
            (name) => !lacking.has(name),
          ),
        ];
  /** What this pretend engine lists among its capabilities now. */
  const capable = (name: string) => localCapabilities().includes(name);
  /** The screenshots saved in the pretend Pictures folder. */
  const savedShots = new Set<string>();

  /** Save data that has no file of its own, as the program does. */
  const saveLocal = async (name: string, dataBase64: string): Promise<string> => {
    if (OLD) throw new Error("Command save_attachment not found");
    await pause(150);
    if (dataBase64.length * 0.75 > MAX_SAVED_BYTES) throw new Error("That is larger than 10 MB, which is the most that can be saved this way.");
    const safe = name.replace(/[^A-Za-z0-9._-]+/g, "-");
    const path = `${SAVED}\\${Math.random().toString(36).slice(2, 10)}-${safe}`;
    if (attachmentKind(path) === "image") pictures.set(path, `data:${imageMime(path)};base64,${dataBase64}`);
    return path;
  };
  /** Where another computer keeps what is put on it. */
  const attachmentsThere = (machine: string) =>
    machine === MOCK_LAPTOP ? "C:\\Users\\sam\\.octet\\attachments\\2026-11\\" : "/home/sam/.octet/attachments/2026-11/";
  /** Which of the other computers a machine id is, when a line to it is there to use. */
  const otherComputer = async (machine: string | null | undefined): Promise<string | null> => {
    const at = await machineAsked(machine);
    return at === null ? null : machine!;
  };

  const computer: Backend = {
    request: async (req, machine) => {
      const at = await machineAsked(machine);
      if (at === "server") return serverRequest(req);
      if (at === "other") return otherRequest(machine!, req);
      return request(req);
    },
    appInfo: async () => ({
      version: "0.3.0",
      home: "C:\\Users\\sam",
      providers: SUBSCRIPTIONS,
      api_providers: API_PROVIDERS,
      octet_home: "C:\\Users\\sam\\.octet",
      computer_name: MOCK_COMPUTER_NAME,
    }),
    // (`?old` shows the app against an engine from before the list.)
    capabilities: async (machine) => {
      if (machine == null || machine === "" || machine === joinedAs?.device) return localCapabilities();
      if (joinedAs === null) throw new Error(NOT_JOINED);
      if ((machine === MOCK_LAPTOP || machine === MOCK_WORKSHOP) && othersShown) {
        // What the copy can do while it is read: only reading.
        return lineTo(machine) === "copy" ? ["mirror"] : OTHER_CAPABILITIES;
      }
      if (machine !== MOCK_SERVER || !serverKnown()) throw new Error(NOT_PART);
      return serverCapabilities();
    },
    portForwardStart: async (machine, port) => {
      if (port <= 0 || port > 65535) throw new Error("Port 0 cannot be forwarded.");
      if (joinedAs === null) throw new Error(NOT_JOINED);
      if (machine !== MOCK_SERVER || !serverKnown()) throw new Error(NOT_PART);
      return 40000 + (port % 10000);
    },
    portForwardStop: async () => undefined,
    connectInfo: async () => connectNow(),
    connectShared: async () => {
      if (joinedAs === null) throw new Error(NOT_JOINED);
      if (connectIs === "stopped") throw new Error(CONNECT_REMOVED);
      if (connectIs === "down") throw new Error("Not connected to Connect right now.");
      if (oldConnect) throw new Error(SHARED_UNKNOWN);
      await pause(150);
      return structuredClone(shared);
    },
    connectSharedUse: async (id) => {
      if (joinedAs === null) throw new Error(NOT_JOINED);
      if (oldConnect) throw new Error(SHARED_UNKNOWN);
      const kept = shared.kept.find((entry) => entry.id === id);
      if (kept === undefined) throw new Error("That kept version is not there any more.");
      await pause(200);
      const now = new Date().toISOString();
      const items = shared.items.filter((item) => !(item.kind === kept.kind && item.name === kept.name));
      shared = {
        items: [...items, { kind: kept.kind, name: kept.name, deleted: false, by: kept.by, at: now }],
        kept: shared.kept.filter((entry) => entry.id !== id),
      };
      return structuredClone(shared);
    },
    connectSharedDrop: async (id) => {
      if (joinedAs === null) throw new Error(NOT_JOINED);
      if (oldConnect) throw new Error(SHARED_UNKNOWN);
      if (!shared.kept.some((entry) => entry.id === id)) throw new Error("That kept version is not there any more.");
      await pause(200);
      shared = { ...shared, kept: shared.kept.filter((entry) => entry.id !== id) };
      return structuredClone(shared);
    },
    attachTo: async (machine, files) => {
      const there = await otherComputer(machine);
      // This computer: nothing travels.
      if (there === null) return Promise.all(files.map((file) => ("path" in file ? Promise.resolve(file.path) : saveLocal(file.name, file.data))));
      if (lineTo(there) === "copy") throw new Error(onlyRead(nameOf(there), there === MOCK_WORKSHOP));
      const PIECE = 192 * 1024;
      const paths: string[] = [];
      for (const [at, file] of files.entries()) {
        const name = "path" in file ? fileName(file.path) : file.name;
        // (The preview does not read the file: a path is "about 600 KB".)
        const size = "data" in file ? Math.floor((file.data.length * 3) / 4) - (file.data.match(/=*$/)?.[0].length ?? 0) : 600_000;
        if (size > ATTACHMENT_MOST) throw new Error(`${name} is larger than 25 MB, which is the most that can be sent to another computer.`);
        const id = file.id ?? String(at);
        for (let sent = Math.min(size, PIECE); ; sent = Math.min(size, sent + PIECE)) {
          await pause(80);
          handlers?.uploadProgress?.(id, sent, size);
          if (sent >= size) break;
        }
        const path = `${attachmentsThere(there)}${Math.random().toString(36).slice(2, 10)}-${name.replace(/[^A-Za-z0-9._-]+/g, "-")}`;
        if (attachmentKind(name) === "image") {
          const picture = "data" in file ? `data:${imageMime(name)};base64,${file.data}` : (pictures.get(file.path) ?? samplePicture(name, "#2a78d6"));
          farPictures.set(`${there}|${path}`, picture);
        }
        paths.push(path);
      }
      return paths;
    },
    sendProject: async (machine, pack, take, about, into) => {
      if (!readyPacks.has(pack)) throw new Error("That is not a copy this window can send.");
      const there = await otherComputer(machine);
      if (there === null) throw new Error("A project is copied to another computer of yours, not to this one.");
      if (lineTo(there) === "copy") throw new Error(onlyRead(nameOf(there), there === MOCK_WORKSHOP));
      const caps = there === MOCK_SERVER ? serverCapabilities() : OTHER_CAPABILITIES;
      if (!caps.includes("project_send")) {
        throw new Error(`${nameOf(there)} runs an older Octet that cannot take a project from another computer. Update Octet there.`);
      }
      const projectsDir = there === MOCK_LAPTOP ? "C:\\Users\\sam\\Projects" : `${SERVER_HOME}/projects`;
      const sep = there === MOCK_LAPTOP ? "\\" : "/";
      const dest = into?.trim() || `${projectsDir}${sep}${about.name}`;
      if (there === MOCK_SERVER && (into == null || into.trim() === "")) {
        const existing = serverFolderMap.get(`${SERVER_HOME}/projects`) ?? [];
        if (existing.some((entry) => entry.name.toLowerCase() === about.name.toLowerCase())) {
          throw new Error(
            `${dest} is already there and holds something, so nothing was copied into it. Rename or remove that folder there first, or use it as it is.`,
          );
        }
      }
      let stopped = false;
      let wakeStop: (() => void) | null = null;
      activeSends.set(take, () => {
        stopped = true;
        wakeStop?.();
      });
      const size = about.size;
      try {
        for (let step = 1; step <= 4; step += 1) {
          await new Promise<void>((resolve) => {
            const timer = setTimeout(resolve, 60);
            wakeStop = () => {
              clearTimeout(timer);
              resolve();
            };
          });
          wakeStop = null;
          if (stopped) throw new Error("The copy was stopped, and nothing of it was kept.");
          const sent = step === 4 ? size : Math.round((size * step) / 4);
          handlers?.uploadProgress?.(take, sent, size);
        }
      } finally {
        activeSends.delete(take);
      }
      const say = (note: Notification) => {
        if (there === MOCK_SERVER) serverTell(note);
        else handlers?.remoteNotify(there, [note]);
      };
      const shouldFailUnpack = unpackFailsNext;
      unpackFailsNext = false;
      let cancelled = false;
      const timers: ReturnType<typeof setTimeout>[] = [];
      clones.set(take, () => {
        cancelled = true;
        for (const timer of timers) clearTimeout(timer);
        say({ project_clone_done: { id: take, error: "The copy was stopped, and nothing of it was kept." } });
      });
      const unpackLines = ["Unpacking…", "Putting the files in place…"];
      unpackLines.forEach((text, at) => {
        timers.push(
          setTimeout(() => {
            if (!cancelled) say({ project_clone_said: { id: take, text } });
          }, 60 * (at + 1)),
        );
      });
      timers.push(
        setTimeout(() => {
          if (cancelled) return;
          clones.delete(take);
          if (shouldFailUnpack) {
            say({ project_clone_done: { id: take, error: `Octet could not unpack ${about.name}: the file did not arrive whole` } });
            return;
          }
          if (there === MOCK_SERVER && (into == null || into.trim() === "")) {
            const list = serverFolderMap.get(`${SERVER_HOME}/projects`) ?? [];
            if (!list.some((entry) => entry.name.toLowerCase() === about.name.toLowerCase())) {
              list.push({ name: about.name, git: about.git });
              serverFolderMap.set(`${SERVER_HOME}/projects`, list);
            }
          }
          say({ project_clone_done: { id: take, path: dest } });
        }, 60 * (unpackLines.length + 1)),
      );
      return dest;
    },
    stopSendingProject: async (take) => {
      activeSends.get(take)?.();
    },
    connectJoin: async (link, name) => {
      await pause(400);
      if (joinedAs !== null) throw new Error("This computer is already part of a Connect. Leave that one first.");
      if (!link.trim().startsWith("octet://join/") || link.trim().length < 20) {
        throw new Error("That is not a pairing link. One starts with octet://join/ and comes from `octet connect pair`.");
      }
      const called = name?.trim() || "This PC";
      connectChanges(() => {
        connectIs = "up";
        turnedAway = null;
        joinedAs = { address: CONNECT_ADDRESS, name: called, device: MOCK_THIS_PC, machine: true };
        const now = new Date().toISOString();
        // While new devices have to be let in, it waits with a code first.
        waitingWith = mustBeLetIn() ? letInCode() : null;
        devices = [
          ...devices.filter((device) => device.id !== MOCK_THIS_PC),
          {
            id: MOCK_THIS_PC,
            name: called,
            machine: true,
            rights: "everything",
            added: now,
            last_seen: null,
            online: true,
            ...(waitingWith !== null ? { waiting: { code: waitingWith, since: now, rights: "everything" as const } } : {}),
          },
        ];
      }, CONNECT_LOST);
      return connectNow();
    },
    connectLeave: async () => {
      await pause(300);
      // (While it waits, it only forgets that Connect here: Cancel.)
      connectChanges(() => {
        joinedAs = null;
        waitingWith = null;
        turnedAway = null;
        devices = devices.filter((device) => device.id !== MOCK_THIS_PC);
      }, "This computer is not connected to that Connect any more.");
      return connectNow();
    },
    connectLetIn: async (id) => {
      await mayDecide();
      const asking = asksNow().find((one) => one.device === id);
      if (asking === undefined) throw new Error(`No device is waiting to be let in as ${id}.`);
      await pause(200);
      devices = devices.map((device) =>
        device.id === id ? { ...device, rights: asking.rights, waiting: null, online: true } : device,
      );
      tellConnect();
      return devicesNow();
    },
    connectRefuse: async (id) => {
      await mayDecide();
      const asking = asksNow().find((one) => one.device === id);
      if (asking === undefined) throw new Error(`No device is waiting to be let in as ${id}.`);
      await pause(200);
      // One that is in already stays as it was; a new one is gone.
      devices = asking.already_in
        ? devices.map((device) => (device.id === id ? { ...device, waiting: null } : device))
        : devices.filter((device) => device.id !== id);
      tellConnect();
      return devicesNow();
    },
    connectGate: async () => {
      if (joinedAs === null) throw new Error(NOT_JOINED);
      if (oldHub) {
        await pause(1500);
        return { approval: null, public: null, tries: null };
      }
      return {
        // Connect says how it lets devices in to every device (in its welcome).
        approval: mustBeLetIn(),
        public: publicAddress,
        tries: waitingWith === null && rights === "everything" ? { ...tries } : null,
      };
    },
    drawAttention: async (text) => {
      attention.push(text);
    },
    connectDevices: async () => {
      if (joinedAs === null) throw new Error(NOT_JOINED);
      if (waitingWith !== null) throw new Error(NOT_IN_YET);
      if (connectIs === "stopped") throw new Error(CONNECT_REMOVED);
      if (connectIs === "down") throw new Error("Not connected to Connect right now.");
      return devicesNow();
    },
    connectRemoveDevice: async (id) => {
      if (joinedAs === null) throw new Error(NOT_JOINED);
      if (waitingWith !== null) throw new Error(NOT_IN_YET);
      if (connectIs === "stopped") throw new Error(CONNECT_REMOVED);
      if (connectIs === "down") throw new Error("Not connected to Connect right now.");
      if (id === joinedAs.device) {
        throw new Error("That is this computer. To take it out of your Connect, leave Connect here instead.");
      }
      const wanted = devices.find((device) => device.id === id);
      if (wanted === undefined) throw new Error("There is no such device in your Connect.");
      // The computer Connect itself runs on stays, as Connect itself says.
      if (id === hubDevice()) {
        throw new Error(
          `Connect runs on ${wanted.name}, so ${wanted.name} cannot be removed from it. To take Connect off that computer, run there: octet connect remove`,
        );
      }
      await pause(200);
      // (Without Server among the devices, it is no machine of the Connect either.)
      connectChanges(() => (devices = devices.filter((device) => device.id !== id)), NOT_PART);
      return devicesNow();
    },
    connectPair: async (look) => {
      if (joinedAs === null) throw new Error(NOT_JOINED);
      if (waitingWith !== null) throw new Error(NOT_IN_YET);
      if (connectIs === "stopped") throw new Error(CONNECT_REMOVED);
      if (connectIs === "down") throw new Error("Not connected to Connect right now.");
      if (rights === "look") throw new Error(LOOK_ONLY);
      await pause(300);
      pairedLook = look;
      return {
        link: MOCK_PAIR_LINK,
        expires: new Date(Date.now() + 5 * 60_000).toISOString(),
        minutes: 5,
        squares: MOCK_PAIR_ROWS.map((row) => [...row].map((square) => square === "#")),
      };
    },
    connectProbe: async () => undefined,
    ready: async () => undefined,
    // (In a browser the browser's own window has the buttons.)
    windowFrame: async () => null,
    // (Only the phone app's program has these.)
    leaveApp: async () => {
      throw new Error("Command leave_app not found");
    },
    appUpdateHeld: async () => {
      throw new Error("Command app_update_held not found");
    },
    appUpdateFetch: async () => {
      throw new Error("Command app_update_fetch not found");
    },
    appUpdateCanInstall: async () => {
      throw new Error("Command app_update_can_install not found");
    },
    appUpdateInstall: async () => {
      throw new Error("Command app_update_install not found");
    },
    stayConnected: async () => {
      throw new Error("Command stay_connected not found");
    },
    setStayConnected: async () => {
      throw new Error("Command set_stay_connected not found");
    },
    notificationOpened: async () => {
      throw new Error("Command notification_opened not found");
    },
    pickFolder: async () => "C:\\Users\\sam\\Projects\\new-idea",
    classifyPaths: async (paths) => ({
      files: paths.filter((p) => /\.[a-z0-9]{1,8}$/i.test(p)),
      dirs: paths.filter((p) => !/\.[a-z0-9]{1,8}$/i.test(p)),
    }),
    setThreadExtraDirs: async (thread, dirs) => {
      const answer = await request({ thread_extra_dirs_set: { thread, dirs } });
      if (typeof answer === "object" && answer !== null && "thread" in answer) return answer.thread;
      throw new Error("Unexpected response.");
    },
    setProjectExtraDirs: async (projectDir, dirs) => {
      const answer = await request({ project_extra_dirs_set: { project_dir: projectDir, dirs } });
      if (typeof answer === "object" && answer !== null && "settings" in answer) return answer.settings;
      throw new Error("Unexpected response.");
    },
    moveThreadProject: async (thread, projectDir) => {
      const answer = await request({ thread_move_project: { thread, project_dir: projectDir } });
      if (typeof answer === "object" && answer !== null && "thread" in answer) return answer.thread;
      throw new Error("Unexpected response.");
    },
    promoteWorktree: async (thread) => {
      const answer = await request({ thread_promote_worktree: { thread } });
      if (typeof answer === "object" && answer !== null && "thread" in answer) return answer.thread;
      throw new Error("Unexpected response.");
    },
    relocateProject: async (from, to) => {
      const answer = await request({ project_relocate: { from, to } });
      if (typeof answer === "object" && answer !== null && "project_relocated" in answer) {
        return answer.project_relocated;
      }
      throw new Error("Unexpected response.");
    },
    setThreadDraft: async (thread, text, updatedAt) => {
      const answer = await request({ thread_draft_set: { thread, text, updated_at: updatedAt } });
      if (typeof answer === "object" && answer !== null && "thread_draft" in answer) {
        return answer.thread_draft.draft ?? null;
      }
      throw new Error("Unexpected response.");
    },
    createSideThread: async (thread, options) => {
      const answer = await request({
        thread_side_create: {
          thread,
          target: options?.target ?? null,
          account: options?.account ?? null,
          profile: options?.profile ?? null,
        },
      });
      if (typeof answer === "object" && answer !== null && "thread" in answer) return answer.thread;
      throw new Error("Unexpected response.");
    },
    signIn: async () => undefined,
    openExternal: async (url) => console.info("open", url),
    openFolder: async (path) => console.info("open folder", path),
    openPath: async (path) => console.info("open", path),
    // The key is looked at and dropped: it is not kept, shown or written out.
    addApiAccount: async (provider, label, key, baseUrl) => {
      await pause(1000);
      const service = API_PROVIDERS.find((entry) => entry.id === provider);
      if (!service) throw new Error("Octet cannot add a key for this service yet.");
      if (service.needs_base_url && (baseUrl ?? "").trim() === "") {
        throw new Error("This service needs its address, for example https://example.com/v1.");
      }
      if (key.length < 8 || key.includes("bad")) throw new Error("The service did not accept this key.");
      const added: Account = {
        id: `a${Date.now()}`,
        provider,
        kind: "api_key",
        label,
        identity: null,
        usage: [],
        exhausted_until: null,
        paused: false,
        created_at: new Date().toISOString(),
        base_url: baseUrl,
        ...(checksUsage(provider, "api_key") ? { usage_check: true } : {}),
      };
      accounts = [...accounts, added];
      if (!catalog.some((entry) => entry.provider === provider)) {
        catalog.push(API_CATALOGS[provider] ?? plainCatalog(provider));
      }
      tell({ accounts }, { catalog: [...catalog] });
      return added;
    },
    // As the window's own program: the token is looked at and dropped (never kept, shown, written
    // out or put into a request); the engine is asked with the account's id alone.
    addGithubTokenAccount: async (label, host, token) => {
      const typed = token.trim();
      if (typed === "") throw new Error("Paste the token first.");
      if (label.trim() === "") throw new Error("A GitHub account needs a name.");
      if (OLD) throw new Error("Command add_github_token_account not found");
      await pause(800);
      if (typed.length < 8 || typed.includes("bad")) throw new Error("GitHub did not accept this token.");
      const answer = await request({
        github_account_add: { id: `gh-${Date.now().toString(36)}`, label: label.trim(), host: host ?? "github.com", login: "", kind: "token" },
      });
      if (typeof answer === "string" || !("github_account" in answer)) throw new Error("GitHub did not accept this token.");
      return answer.github_account;
    },
    // As the window's own program (`server_add`): the key is made, or read from the key file, locked with the
    // passphrase and kept in the (pretend) key store; the engine is told its id and its public half only.
    // A passphrase is looked at and kept only where the pretend key store keeps it: never shown or written out.
    serverAdd: async (input) => {
      if (OLD || !capable(SERVERS_OF_PROJECTS)) throw new Error("Command server_add not found");
      const passphrase = input.passphrase ?? "";
      const file = input.keyFile ?? null;
      if (passphrase !== "" && passphrase.length < 8) throw new Error("A passphrase needs at least 8 characters.");
      if (file === null && passphrase === "") {
        // Neither: the engine makes a key without a passphrase (where its key store allows that).
        const answer = await request({ server_add: { ...input, make: true } });
        if (typeof answer === "string" || !("server" in answer)) throw new Error("There is no such server.");
        return answer.server;
      }
      if (file !== null) {
        await pause(200);
        if (/large/i.test(file)) throw new Error(`${file} is too large to be a private key.`);
        if (/rsa/i.test(file)) throw new Error(NO_RSA);
        if (/locked/i.test(file) && (input.keyFilePassphrase ?? "") === "") throw new Error(KEY_FILE_LOCKED);
        if (passphrase === "" && serverKeysLocked) throw new Error(NEEDS_PASSPHRASE);
      } else {
        await pause(300);
      }
      const id = `srv-${Math.random().toString(36).slice(2, 10)}`;
      const name = input.name.trim();
      serverKeys.set(id, passphrase);
      const told = {
        project: input.project,
        name: input.name,
        host: input.host,
        user: input.user,
        ...(input.port !== undefined ? { port: input.port } : {}),
        ...(input.note !== undefined ? { note: input.note } : {}),
        ...(input.rule !== undefined ? { rule: input.rule } : {}),
        make: false,
        locked: passphrase !== "",
        id,
        key: pretendKey(name, `SHA256:${Math.random().toString(36).slice(2).padEnd(43, "k").slice(0, 43)}`),
      };
      let answer: Response;
      try {
        answer = await request({ server_add: told });
      } catch (err) {
        // The engine refused: nothing stays in the key store.
        serverKeys.delete(id);
        throw err;
      }
      if (typeof answer === "string" || !("server" in answer)) throw new Error("There is no such server.");
      if (passphrase === "") return answer.server;
      // Opened at once with the same passphrase.
      const opened = await request({ server_unlock: { id, passphrase } });
      return typeof opened !== "string" && "server" in opened ? opened.server : answer.server;
    },
    serverUnlock: async (id, passphrase) => {
      if (OLD || !capable(SERVERS_OF_PROJECTS)) throw new Error("Command server_unlock not found");
      const answer = await request({ server_unlock: { id, passphrase } });
      if (typeof answer === "string" || !("server" in answer)) throw new Error("There is no such server.");
      return answer.server;
    },
    pickKeyFile: async () => {
      if (OLD) throw new Error("Command pick_key_file not found");
      return keyFileChosen;
    },
    // As the window's own program (`secret_add`, `secret_set`, `secret_unlock`, `secret_passphrase`, `secret_ask_once`): what carries a
    // value or the passphrase goes to this computer's engine, as the program sends it, and nowhere else.
    secretAdd: async (input) => {
      if (OLD || !capable(SECRETS_KEPT)) throw new Error("Command secret_add not found");
      const answer = await request({
        secret_add: { name: input.name.trim(), ...(input.note !== undefined ? { note: input.note } : {}), rule: input.rule ?? "ask", value: input.value },
      });
      if (typeof answer === "string" || !("secrets" in answer)) throw new Error(SECRET_NO_SUCH);
      return answer.secrets;
    },
    secretSet: async (name, value) => {
      if (OLD || !capable(SECRETS_KEPT)) throw new Error("Command secret_set not found");
      const answer = await request({ secret_set: { name: name.trim(), value } });
      if (typeof answer === "string" || !("secrets" in answer)) throw new Error(SECRET_NO_SUCH);
      return answer.secrets;
    },
    secretUnlock: async (passphrase) => {
      if (OLD || !capable(SECRETS_KEPT)) throw new Error("Command secret_unlock not found");
      const answer = await request({ secret_unlock: { passphrase } });
      if (typeof answer === "string" || !("secrets" in answer)) throw new Error(SECRET_NO_SUCH);
      return answer.secrets;
    },
    secretPassphrase: async (old, next) => {
      if (OLD || !capable(SECRETS_KEPT)) throw new Error("Command secret_passphrase not found");
      // (An empty text counts as left out, as the program takes it.)
      const answer = await request({
        secret_passphrase: { ...(old !== null && old !== "" ? { old } : {}), ...(next !== null && next !== "" ? { new: next } : {}) },
      });
      if (typeof answer === "string" || !("secrets" in answer)) throw new Error(SECRET_NO_SUCH);
      return answer.secrets;
    },
    secretAskOnce: async (name, passphrase) => {
      if (OLD || !capable(SECRETS_KEPT)) throw new Error("Command secret_ask_once not found");
      const answer = await request({ secret_ask_once: { name, passphrase } });
      if (typeof answer === "string" || !("secrets" in answer)) throw new Error(SECRET_NO_SUCH);
      return answer.secrets;
    },
    saveAttachment: async (name, dataBase64) => {
      if (OLD) throw new Error("Command save_attachment not found");
      if (dataBase64.length * 0.75 > MAX_SAVED_BYTES) throw new Error("That is larger than 10 MB, which is the most that can be attached this way.");
      return saveLocal(name, dataBase64);
    },
    pickFiles: async () => {
      if (OLD) throw new Error("Command pick_files not found");
      // The pretend file dialog hands over a picture and a text file, new ones each time.
      picked += 1;
      const picture = `C:\\Users\\sam\\Pictures\\screenshot-${picked}.png`;
      pictures.set(picture, samplePicture(`Screenshot ${picked}`, picked % 2 === 0 ? "#b45309" : "#2a78d6"));
      return [picture, `C:\\Users\\sam\\Documents\\notes-${picked}.md`];
    },
    readImage: async (_thread, path, machine) => {
      if (OLD) throw new Error("Command read_image not found");
      const there = await otherComputer(machine);
      if (there !== null) {
        const kept = farPictures.get(`${there}|${path}`);
        if (kept !== undefined) return kept;
        if (lineTo(there) === "copy") {
          throw new Error(
            there === MOCK_WORKSHOP
              ? "Workshop is closed to other devices right now, so its files cannot be shown now."
              : `${nameOf(there)} is off, so its files cannot be shown now.`,
          );
        }
        if (attachmentKind(path) !== "image") throw new Error(`${path} is not a picture attached to one of your messages.`);
        // Fetched from there, piece by piece, and kept while the window is open.
        await pause(400);
        const fetched = samplePicture(fileName(path), "#7c3aed");
        farPictures.set(`${there}|${path}`, fetched);
        return fetched;
      }
      await pause(120);
      const picture = pictures.get(path);
      if (picture === undefined) throw new Error(`The picture ${fileName(path)} can no longer be read.`);
      return picture;
    },
    // The values are looked at and dropped: only the names of them are kept.
    saveMcpServer: async (server) => {
      if (OLD) throw new Error("Command save_mcp_server not found");
      await pause(500);
      const http = server.url !== undefined;
      const saved: SampleServer = {
        name: server.name,
        source: "user",
        kind: http ? "http" : "stdio",
        summary: http
          ? server.url!
          : [server.command ?? "", ...(server.args ?? [])].map((word) => (/\s/.test(word) ? `"${word}"` : word)).join(" "),
        env_keys: Object.keys((http ? server.headers : server.env) ?? {}),
        ...(!http && server.eager === true ? { eager: true } : {}),
      };
      ownServers = [...ownServers.filter((entry) => entry.name !== server.name), saved];
      return serversFor(null);
    },
    removeMcpServer: async (name) => {
      if (OLD) throw new Error("Command remove_mcp_server not found");
      await pause(300);
      ownServers = ownServers.filter((entry) => entry.name !== name);
      return serversFor(null);
    },
    // The browser hands dropped files to the page itself; there is no program to tell about them.
    onFileDrop: async () => () => undefined,
    saveTextFile: async (suggestedName) => {
      if (OLD) throw new Error("Command save_text_file not found");
      await pause(400);
      return `C:\\Users\\sam\\Documents\\${suggestedName}`;
    },
    // A browser has no "Save as" for the page: the picture goes as a download.
    saveImage: async (suggestedName, dataBase64) => {
      const link = document.createElement("a");
      link.href = `data:application/octet-stream;base64,${dataBase64}`;
      link.download = suggestedName;
      link.click();
      return null;
    },
    // There is no program to put a picture on the clipboard: the page does it itself.
    copyImage: async () => {
      throw new Error("Command copy_image not found");
    },
    // A pretend Pictures folder (the camera shows only with `octetMock.savesFiles(true)`): never over a name taken.
    saveScreenshot: async (name) => {
      await pause(150);
      const dot = name.lastIndexOf(".");
      const [stem, ending] = dot > 0 ? [name.slice(0, dot), name.slice(dot)] : [name, ""];
      let path = `C:\\Users\\sam\\Pictures\\Octet\\${name}`;
      for (let count = 2; savedShots.has(path); count++) path = `C:\\Users\\sam\\Pictures\\Octet\\${stem} (${count})${ending}`;
      savedShots.add(path);
      return path;
    },
    showScreenshot: async (path) => console.info("show in folder", path),
    openAttached: async (thread, path, reveal) => console.info(reveal ? "reveal" : "open", thread, path),
    // In a browser the page may read the clipboard when the browser lets it.
    clipboardText: () => pageClipboard(),
    updateCheck: async () => (new URLSearchParams(location.search).has("update") ? "0.4.0" : null),
    updateInstall: async () => new Promise<string>((resolve) => setTimeout(() => resolve("0.4.0"), 3000)),
    uninstall: async () => {
      if (OLD) throw new Error("Command uninstall not found");
      await pause(600);
    },
    voiceModels: async () => {
      if (OLD) throw new Error("Command voice_models not found");
      return speechModels;
    },
    // Counts up over about three seconds; nothing is fetched.
    voiceDownload: async (id) => {
      if (OLD) throw new Error("Command voice_download not found");
      const model = speechModel(id);
      if (downloading) throw new Error("Another speech model is being downloaded. Wait for it to finish.");
      const mine = { id, cancelled: false };
      downloading = mine;
      try {
        const steps = 30;
        const from = Math.min(model.partly, model.bytes);
        for (let step = 1; step <= steps; step += 1) {
          await pause(100);
          const have = Math.round(from + ((model.bytes - from) * step) / steps);
          if (mine.cancelled) {
            changeSpeechModel(id, { partly: have });
            return "cancelled";
          }
          for (const heard of downloadHeard) heard({ id, have, of: model.bytes });
        }
        changeSpeechModel(id, { downloaded: true, partly: 0 });
        return "done";
      } finally {
        downloading = null;
      }
    },
    voiceCancelDownload: async () => {
      if (downloading) downloading.cancelled = true;
    },
    voiceRemove: async (id) => {
      if (OLD) throw new Error("Command voice_remove not found");
      speechModel(id);
      await pause(200);
      changeSpeechModel(id, { downloaded: false, partly: 0 });
    },
    // The sound is looked at and dropped: the preview hears the same thing every time.
    voiceTranscribe: async (model, _language, _words, audioBase64) => {
      if (OLD) throw new Error("Command voice_transcribe not found");
      if (audioBase64 === "") return "";
      if (!speechModel(model).downloaded) {
        throw new Error("That speech model is not downloaded yet. Download it in Settings → Voice.");
      }
      return heard("This is what the preview heard.");
    },
    // Nothing is asked of OpenRouter: a short made-up list.
    voiceCloudModels: async () => {
      if (OLD) throw new Error("Command voice_cloud_models not found");
      await pause(500);
      return [
        { id: "preview/speech-small", name: "Preview Speech Small" },
        { id: "preview/speech-large", name: "Preview Speech Large" },
        { id: "preview/speech-many-languages", name: "Preview Speech, many languages" },
      ];
    },
    // Nothing is sent anywhere: the same checks as the app program, and a made-up sentence.
    voiceTranscribeCloud: async (provider, account, model, _language, _words, audioBase64) => {
      if (OLD) throw new Error("Command voice_transcribe_cloud not found");
      const wanted = { openai: "openai-api", xai: "xai-api", openrouter: "openrouter" }[provider];
      const known = accounts.find((entry) => entry.id === account);
      if (!known || known.kind !== "api_key" || known.provider !== wanted || (known.base_url ?? "").trim() !== "") {
        throw new Error("That account cannot be used for dictation with this service. Choose another in Settings → Voice.");
      }
      if (provider === "openrouter" && model === null) {
        throw new Error("Choose a speech model for OpenRouter in Settings → Voice.");
      }
      if (audioBase64 === "") return "";
      return heard("This is what the preview heard, as a service would have written it.");
    },
    voiceStop: async () => stopTranscribing?.(),
    // No microphone is switched on: the level moves like someone talking, and
    // what comes back is a second of silence.
    record: async (_deviceId, onLevel) => {
      await pause(300);
      const began = Date.now();
      const moving = setInterval(() => {
        const at = (Date.now() - began) / 1000;
        // Words come in bursts, with a breath now and then.
        const breath = Math.sin(at * 1.3) < -0.75;
        const word = 0.45 + 0.25 * Math.sin(at * 9) + 0.2 * (Math.random() - 0.5);
        onLevel(breath ? 0.04 + 0.04 * Math.random() : Math.max(0, Math.min(1, word)));
      }, 70);
      return {
        stop: async () => {
          clearInterval(moving);
          return new Int16Array(16_000);
        },
        cancel: () => clearInterval(moving),
      };
    },
    // The preview has no microphones to choose from: only the computer's own choice is offered.
    microphones: async () => [],
    onVoiceDownload: async (handler) => {
      downloadHeard.add(handler);
      return () => {
        downloadHeard.delete(handler);
      };
    },
    listen: async (given) => {
      handlers = given;
      // Keep one thread busy so the "working" look can be seen.
      setTimeout(() => given.connected("0.3.0"), 0);
      // (Nothing is said about Connect here: like the program, the stand-in
      // only tells changes. What is true already is in `connectInfo`.)
    },
  };
  if (!PHONE) return computer;

  // ───────── the phone (`?phone`) ─────────
  //
  // The preview plays the phone app's program: a device of the Connect that
  // runs no threads itself ("Sam's phone"). The computer the preview plays
  // otherwise is "PC" here, one of four computers: Server (Connect runs on
  // it), PC (it can be switched off; Connect keeps a copy of its
  // conversations), Laptop (off, with a copy) and Workshop (closed to other
  // devices). Only what the phone's program offers is there (see
  // `docs`/the brief of stage 4 T4): everything else is a command the program
  // does not know. With `?phone&alone` it starts without having joined.
  //
  //   octetMock.pc("off")               PC is switched off (`"on"`: back)
  //   octetMock.removed()               the phone is removed from the Connect on another device
  //   octetMock.oldServer(true)         Server's Octet is from before `services`
  //   octetMock.late("server", 1500)    the phone's line to Server comes back 1.5 s after the others (`0`: with them)
  //   octetMock.left()                  how often Back on the list asked the app to go to the background
  //   octetMock.phoneApp("0.4.0")       Connect keeps Octet 0.4.0 for phones (`null`: none; `?phone&update` starts with it)
  //   octetMock.phoneAppFails("signature" | "short" | "gone" | null)  the next fetch fails that way (once)
  //   octetMock.mayInstall(false)       Android first asks whether Octet may install updates
  //   octetMock.handed()                how often the update was handed to Android's installer
  //   octetMock.server(…), .laptop(…), .workshop(…), .connect(…), .rights(…)  as for the computer
  let phoneJoined: ConnectInfo["joined"] = ALONE
    ? null
    : { address: CONNECT_ADDRESS, name: MOCK_PHONE_NAME, device: MOCK_PHONE, machine: false };
  /** The phone was removed from the Connect: nothing is tried any more. */
  let phoneStopped = false;
  /** The phone joined and waits to be let in, with this code (`octetMock.letMeIn()` and the others decide). */
  let phoneWaiting: string | null = null;
  /** The phone waited and was not let in: Connect's sentence, until it joins again. */
  let phoneTurnedAway: string | null = null;
  let pcIs: "on" | "off" = "on";
  /** PC was removed from the Connect (by this phone). */
  let pcRemoved = false;
  /** Server's Octet does not know `services` yet. */
  let serverOld = false;
  /** How often the page asked the app to go to the background (Back on the list; `octetMock.left()`). */
  let leftTimes = 0;
  /** The phone app Connect keeps (`octetMock.phoneApp`); the phone itself is 0.3.0. */
  let phoneAppKept: string | null = new URLSearchParams(location.search).has("update") ? "0.4.0" : null;
  /** How the next fetch of it fails, once. */
  let phoneAppFails: "signature" | "short" | "gone" | null = null;
  /** Whether Android lets Octet install updates without asking first. */
  let mayInstall = true;
  /** Stay connected for notifications (kept on the phone); whether Android lets Octet show notifications; the last tap on one. */
  let stayOn = false;
  let notificationsAllowed = true;
  // (`?phone&tapped=server:s2`: a tap on that notification started the app.)
  let tap: NotificationTap | null = (() => {
    const given = new URLSearchParams(location.search).get("tapped");
    if (given === null) return null;
    const [machine = "", thread] = given.split(":");
    const ids: Record<string, string> = { server: MOCK_SERVER, pc: MOCK_THIS_PC, laptop: MOCK_LAPTOP, workshop: MOCK_WORKSHOP };
    return { machine: ids[machine] ?? machine, thread: thread ?? null };
  })();
  /** The fetched version, once checked; how often it was handed to Android's installer. */
  let phoneAppFetched: string | null = null;
  let handedTimes = 0;
  const PHONE_APP_SIZE = 41_000_000;
  const newerThanThePhone = (version: string | null) =>
    version !== null && version.localeCompare("0.3.0", undefined, { numeric: true }) > 0;
  let page: Handlers | null = null;
  const PC_ID = MOCK_THIS_PC;
  const joinedOk = () => phoneJoined !== null && !phoneStopped && phoneWaiting === null;
  /** What the phone's line to PC reads now; `null`: there is none. */
  const pcLine = (): "machine" | "copy" | null =>
    !joinedOk() || pcRemoved || connectIs !== "up" ? null : pcIs === "on" ? "machine" : "copy";
  /** Every line the phone has, by machine. */
  const phoneLines = (): Record<string, "machine" | "copy" | null> => ({
    [PC_ID]: pcLine(),
    [MOCK_SERVER]: joinedOk() ? lineTo(MOCK_SERVER) : null,
    [MOCK_LAPTOP]: joinedOk() ? lineTo(MOCK_LAPTOP) : null,
    [MOCK_WORKSHOP]: joinedOk() ? lineTo(MOCK_WORKSHOP) : null,
  });
  // (An Octet from before `services` is from before `dictation` too.)
  const withServices = (capabilities: readonly string[], old: boolean) =>
    old ? [...capabilities] : [...capabilities, "services", "dictation"];
  const phoneInfo = (): ConnectInfo => {
    if (phoneJoined === null) {
      return {
        joined: null,
        state: "none",
        why: null,
        rights: null,
        hub: false,
        machines: [],
        shared: null,
        secrets: null,
        code: null,
        asking: [],
        refused: phoneTurnedAway,
      };
    }
    if (phoneWaiting !== null) {
      const up = connectIs === "up";
      return {
        joined: { ...phoneJoined },
        state: up ? "waiting" : "down",
        why: up ? null : CONNECT_LOST,
        rights: null,
        hub: false,
        machines: [],
        shared: null,
        secrets: null,
        code: phoneWaiting,
        asking: [],
        refused: null,
      };
    }
    const inner = connectNow();
    const lines = phoneLines();
    const machines = inner.machines
      .filter((machine) => !(machine.id === PC_ID && pcRemoved))
      .map((machine): ConnectInfo["machines"][number] => {
        if (machine.id === PC_ID) {
          const on = pcIs === "on";
          const line = lines[PC_ID] ?? null;
          return {
            ...machine,
            here: false,
            capabilities: withServices(machine.capabilities, false),
            online: on,
            last_seen: on ? null : minutesAgo(2),
            reach: !on ? "off" : line !== null ? "up" : "down",
            why: on && line === null ? (phoneStopped ? CONNECT_REMOVED : CONNECT_LOST) : null,
            copy: true,
            reading: line,
          };
        }
        const capabilities = machine.id === MOCK_SERVER ? withServices(machine.capabilities, serverOld) : machine.capabilities;
        if (!phoneStopped) return { ...machine, capabilities };
        return { ...machine, capabilities, reach: machine.online ? "down" : "off", why: CONNECT_REMOVED, reading: null };
      });
    return {
      joined: { ...phoneJoined },
      state: phoneStopped ? "stopped" : inner.state,
      why: phoneStopped ? CONNECT_REMOVED : inner.why,
      rights,
      hub: false,
      machines,
      // A device that is not a machine takes no part in the shared set.
      shared: null,
      secrets: null,
      code: null,
      asking: phoneStopped ? [] : (inner.asking ?? []),
      letting_in: phoneStopped || inner.state !== "up" ? null : (inner.letting_in ?? null),
      refused: null,
    };
  };
  /** How much later than the others the phone's line to a machine comes back (`octetMock.late`), by machine. */
  const lateBy = new Map<string, number>();
  /** A line came up: told at once, or as much later as that machine's line is late (if it is still up then). */
  const lineUp = (id: string, version: string, copy: boolean) => {
    const ms = lateBy.get(id) ?? 0;
    if (ms === 0) {
      page?.remoteConnected(id, version, copy);
      return;
    }
    setTimeout(() => {
      if (joinedOk() && (phoneLines()[id] ?? null) !== null) page?.remoteConnected(id, version, copy);
    }, ms);
  };
  /** Go from one state to the next, telling the page what the phone's program would. */
  const phoneChanges = (change: () => void, why: string, only?: readonly string[]) => {
    const before = phoneLines();
    change();
    const after = phoneLines();
    for (const id of only ?? Object.keys(after)) {
      const [was, now] = [before[id] ?? null, after[id] ?? null];
      if (was === now) continue;
      if (was !== null) setTimeout(() => page?.remoteDisconnected(id, why), 0);
      if (now !== null) setTimeout(() => lineUp(id, SERVER_VERSION, now === "copy"), 0);
    }
    const info = phoneInfo();
    setTimeout(() => page?.connect(info), 0);
  };
  // The computer's switches tell about Server, Laptop and Workshop themselves; what they do to PC's line is told here.
  const switchesOf = (globalThis as { octetMock?: Record<string, (...args: never[]) => unknown> }).octetMock!;
  for (const [name, plain] of Object.entries(switchesOf)) {
    switchesOf[name] = (...args: never[]) => {
      let said: unknown;
      phoneChanges(() => (said = plain(...args)), CONNECT_LOST, [PC_ID]);
      return said;
    };
  }
  Object.assign(switchesOf, {
    pc: (to: "on" | "off") => {
      if (to !== "on" && to !== "off") return 'Say "on" or "off".';
      phoneChanges(() => (pcIs = to), to === "on" ? "PC is on again." : "PC is not connected right now.");
      return `PC is ${to}.`;
    },
    removed: () => {
      // (The phone's quiet line hears it too: it stops, and the switch is off.)
      stayOn = false;
      phoneChanges(() => (phoneStopped = true), CONNECT_REMOVED);
      return "The phone was removed from the Connect.";
    },
    // The phone waits to be let in (joined while `approval` is on): what happens next.
    letMeIn: () => {
      if (phoneWaiting === null) return "The phone is not waiting: octetMock.approval(true), then join.";
      phoneChanges(() => (phoneWaiting = null), CONNECT_LOST);
      return "The phone was let in.";
    },
    refuseMe: () => phoneTurnedAwayWith(NOT_LET_IN),
    tooLate: () => phoneTurnedAwayWith(LET_IN_TOO_LATE),
    oldServer: (old: boolean) => {
      serverOld = old === true;
      setTimeout(() => page?.connect(phoneInfo()), 0);
      return serverOld ? "Server's Octet is from before `services`." : "Server's Octet knows `services`.";
    },
    left: () => `The app was asked to go to the background ${leftTimes} ${leftTimes === 1 ? "time" : "times"}.`,
    phoneApp: (version: string | null) => {
      phoneAppKept = version;
      return version === null ? "Connect keeps no phone app." : `Connect keeps Octet ${version} for phones.`;
    },
    phoneAppFails: (how: "signature" | "short" | "gone" | null) => {
      phoneAppFails = how;
      return how === null ? "The next fetch works." : `The next fetch fails: ${how}.`;
    },
    mayInstall: (may: boolean) => {
      mayInstall = may === true;
      return mayInstall ? "Android lets Octet install updates." : "Android first asks whether Octet may install updates.";
    },
    handed: () => `The update was handed to Android's installer ${handedTimes} ${handedTimes === 1 ? "time" : "times"}.`,
    notificationsAllowed: (may: boolean) => {
      notificationsAllowed = may === true;
      return notificationsAllowed ? "Android lets Octet show notifications." : "Android does not let Octet show notifications.";
    },
    stay: () => (stayOn ? "The phone stays connected for notifications." : "The phone does not stay connected for notifications."),
    // A tap on one of the phone's notifications (thread null: the alert named none); the app comes to the front.
    tapped: (machine: "server" | "pc" | "laptop" | "workshop", thread: string | null) => {
      const id = { server: MOCK_SERVER, pc: PC_ID, laptop: MOCK_LAPTOP, workshop: MOCK_WORKSHOP }[machine] ?? machine;
      tap = { machine: id, thread };
      return thread === null ? `A tap on a notification of ${machine}.` : `A tap on the notification of ${thread} on ${machine}.`;
    },
    late: (machine: "server" | "pc" | "laptop" | "workshop", ms: number) => {
      const id = { server: MOCK_SERVER, pc: PC_ID, laptop: MOCK_LAPTOP, workshop: MOCK_WORKSHOP }[machine];
      if (id === undefined || !(ms >= 0)) return 'Say "server", "pc", "laptop" or "workshop", and how many milliseconds.';
      lateBy.set(id, ms);
      return ms === 0 ? `The line to ${machine} comes back with the others.` : `The line to ${machine} comes back ${ms} ms after the others.`;
    },
  });
  /** The phone's own requests are refused before they go anywhere, as its program refuses them. */
  const joinedFirst = () => {
    if (phoneJoined === null) throw new Error(PHONE_NOT_JOINED);
    if (phoneWaiting !== null) throw new Error(NOT_IN_YET);
    if (phoneStopped) throw new Error(CONNECT_REMOVED);
  };
  /** The phone waited and is not let in: it is no part of that Connect, and is told why. */
  function phoneTurnedAwayWith(why: string): string {
    if (phoneWaiting === null) return "The phone is not waiting: octetMock.approval(true), then join.";
    phoneChanges(() => {
      phoneWaiting = null;
      phoneJoined = null;
      phoneTurnedAway = why;
    }, CONNECT_LOST);
    return why;
  }
  const services = (): Response => ({ services: { providers: SUBSCRIPTIONS, api_providers: API_PROVIDERS } });
  /** The devices as the phone is told them: itself by the name it joined with, online; PC gone once removed. */
  const asThePhoneSees = (list: ConnectDevice[]): ConnectDevice[] =>
    list
      .filter((device) => !(device.id === PC_ID && pcRemoved))
      .map((device) => (device.id === MOCK_PHONE ? { ...device, name: phoneJoined!.name, online: true, last_seen: null } : device));
  /** PC's engine, or Connect's copy of it while it is off. */
  const pcRequest = async (req: Request): Promise<Response> => {
    const line = pcLine();
    if (line === null) {
      await pause(300);
      throw new Error("PC cannot be reached right now.");
    }
    const asked = typeof req === "string" ? req : (Object.keys(req)[0] ?? "");
    if (line === "copy") {
      if (["thread_list", "thread_subscribe", "thread_unsubscribe", "mark_read", "search"].includes(asked)) return request(req);
      throw new Error(onlyRead("PC", false));
    }
    if (rights === "look" && typeof req !== "string" && !LOOKS.has(asked)) {
      throw new Error("This device may only look at PC. Nothing can be changed there from here.");
    }
    if (asked === "services") return services();
    if (DICTATION.has(asked)) return dictationAt(req, PC_ID);
    return request(req);
  };
  // Dictation for the phone (capability `dictation`): the machine that stands in writes the recording down.
  // Server has no speech model and no API key; PC has the first model downloaded and the API keys of the
  // computer the preview plays. Nothing is sent anywhere, and the sound is dropped with the answer.
  const DICTATION = new Set(["dictation_put", "dictation_write", "dictation_stop", "dictation_cleanup", "speech_models", "cloud_speech_models"]);
  const pcModels = (): SpeechModel[] =>
    speechModels.map((model, at) => (at === 0 ? { ...model, downloaded: true, partly: 0 } : model));
  const recordings = new Map<string, string>();
  const givenUp = new Set<string>();
  const stopping = new Map<string, () => void>();
  const dictationAt = async (req: Request, machine: string): Promise<Response> => {
    if (typeof req === "string") throw new Error("That is not a dictation.");
    const pc = machine === PC_ID;
    if ("speech_models" in req) {
      return { speech_models: pc ? pcModels() : speechModels.map((model) => ({ ...model, downloaded: false, partly: 0 })) };
    }
    if ("cloud_speech_models" in req) return { cloud_speech_models: await computer.voiceCloudModels() };
    if ("dictation_put" in req) {
      const { id, index, data } = req.dictation_put;
      if (givenUp.has(id)) throw new Error("Stopped.");
      recordings.set(id, index === 0 ? data : (recordings.get(id) ?? "") + data);
      return "ok";
    }
    if ("dictation_stop" in req) {
      const { id } = req.dictation_stop;
      givenUp.add(id);
      recordings.delete(id);
      stopping.get(id)?.();
      return "ok";
    }
    if ("dictation_cleanup" in req) {
      const raw = req.dictation_cleanup.text.trim();
      if (raw === "") return { text: { text: req.dictation_cleanup.text } };
      const cleaned = raw.charAt(0).toUpperCase() + raw.slice(1) + (/[.!?]$/.test(raw) ? "" : ".");
      return { text: { text: cleaned } };
    }
    if (!("dictation_write" in req)) throw new Error("That is not a dictation.");
    const { id, place } = req.dictation_write;
    const audio = recordings.get(id);
    recordings.delete(id);
    if (givenUp.has(id)) throw new Error("Stopped.");
    if (audio === undefined) throw new Error("That recording is not here any more. Record it again.");
    const name = pc ? "PC" : "Server";
    if ("computer" in place) {
      // As the engine: no model named, the first one downloaded there.
      const there = pc ? pcModels() : [];
      const wanted = place.computer.model;
      if (wanted === null && !there.some((entry) => entry.downloaded)) {
        throw new Error("There is no speech model on this computer yet. Download one in Octet on this computer, under Settings → Voice.");
      }
      if (wanted !== null && !there.some((entry) => entry.id === wanted && entry.downloaded)) {
        throw new Error("That speech model is not downloaded yet. Download it in Settings → Voice.");
      }
    } else {
      const { provider, account } = place.service;
      const wanted = { openai: "openai-api", xai: "xai-api", openrouter: "openrouter" }[provider];
      const known = (pc ? accounts : serverAccounts).find((entry) => entry.id === account);
      if (!known || known.kind !== "api_key" || known.provider !== wanted || (known.base_url ?? "").trim() !== "") {
        const service = { openai: "OpenAI", xai: "Grok", openrouter: "OpenRouter" }[provider];
        throw new Error(`That account cannot be used for dictation with ${service}. Choose another in Settings → Voice.`);
      }
    }
    return new Promise<Response>((resolve, reject) => {
      const done = setTimeout(() => {
        stopping.delete(id);
        resolve({ text: { text: `This is what ${name} heard.` } });
      }, 1200);
      stopping.set(id, () => {
        clearTimeout(done);
        stopping.delete(id);
        reject(new Error("Stopped."));
      });
    });
  };
  const unknown = (command: string) => async (): Promise<never> => {
    throw new Error(`Command ${command} not found`);
  };
  return {
    request: async (req, machine, requestId) => {
      if (machine == null || machine === "") throw new Error(PHONE_NO_THREADS);
      joinedFirst();
      if (machine === PC_ID) {
        if (pcRemoved) throw new Error(NOT_PART);
        return pcRequest(req);
      }
      if (typeof req !== "string" && "services" in req && machine === MOCK_SERVER && !serverOld && serverReached()) return services();
      const asked = typeof req === "string" ? req : (Object.keys(req)[0] ?? "");
      if (machine === MOCK_SERVER && !serverOld && DICTATION.has(asked)) {
        if (!serverReached()) throw new Error("Server cannot be reached right now.");
        if (rights === "look" && !LOOKS.has(asked)) throw new Error(MAY_ONLY_LOOK);
        return dictationAt(req, MOCK_SERVER);
      }
      return computer.request(req, machine, requestId);
    },
    capabilities: async (machine) => {
      if (machine == null || machine === "") throw new Error(PHONE_NO_THREADS);
      joinedFirst();
      if (machine === PC_ID) return pcLine() === "copy" ? ["mirror"] : withServices(localCapabilities(), false);
      if (machine === MOCK_SERVER) return withServices(await computer.capabilities(machine), serverOld);
      return computer.capabilities(machine);
    },
    portForwardStart: unknown("port_forward_start"),
    portForwardStop: async () => undefined,
    appInfo: async () => ({ version: "0.3.0", phone: true, home: null, providers: [], computer_name: MOCK_PHONE_NAME }),
    connectInfo: async () => phoneInfo(),
    connectJoin: async (link, name) => {
      await pause(400);
      if (phoneJoined !== null) throw new Error("This phone is already part of a Connect. Remove it from that one first.");
      if (!link.trim().startsWith("octet://join/") || link.trim().length < 20) {
        throw new Error("That is not a pairing link. One starts with octet://join/ and comes from `octet connect pair`.");
      }
      phoneChanges(() => {
        phoneJoined = { address: CONNECT_ADDRESS, name: name?.trim() || MOCK_PHONE_NAME, device: MOCK_PHONE, machine: false };
        phoneStopped = false;
        pcRemoved = false;
        phoneTurnedAway = null;
        // While new devices have to be let in, it waits with a code first.
        phoneWaiting = mustBeLetIn() ? letInCode() : null;
      }, CONNECT_LOST);
      return phoneInfo();
    },
    connectLeave: async () => {
      await pause(300);
      // Leaving stops the phone's quiet line, and the switch is off.
      stayOn = false;
      phoneChanges(() => {
        phoneJoined = null;
        phoneStopped = false;
        phoneWaiting = null;
        phoneTurnedAway = null;
      }, "This phone is not connected to that Connect any more.");
      return phoneInfo();
    },
    connectLetIn: async (id) => {
      joinedFirst();
      return asThePhoneSees(await computer.connectLetIn(id));
    },
    connectRefuse: async (id) => {
      joinedFirst();
      return asThePhoneSees(await computer.connectRefuse(id));
    },
    connectGate: async () => {
      if (phoneJoined === null) throw new Error(PHONE_NOT_JOINED);
      // Connect never runs on a phone: it says how it lets devices in in its welcome, as to every device.
      return phoneWaiting !== null ? { approval: null, public: null, tries: null } : await computer.connectGate();
    },
    // (The phone's program has no notification of its own for this yet.)
    drawAttention: unknown("draw_attention"),
    connectDevices: async () => {
      joinedFirst();
      return asThePhoneSees(await computer.connectDevices());
    },
    connectRemoveDevice: async (id) => {
      joinedFirst();
      if (id === MOCK_PHONE) throw new Error("That is this phone. To take it out of your Connect, remove it below instead.");
      if (id === PC_ID) {
        await pause(200);
        phoneChanges(() => (pcRemoved = true), NOT_PART);
        return asThePhoneSees(await computer.connectDevices());
      }
      return asThePhoneSees(await computer.connectRemoveDevice(id));
    },
    connectPair: async (look) => {
      joinedFirst();
      return computer.connectPair(look);
    },
    connectProbe: async () => undefined,
    connectShared: async () => {
      joinedFirst();
      return computer.connectShared();
    },
    connectSharedUse: async (id) => {
      joinedFirst();
      return computer.connectSharedUse(id);
    },
    connectSharedDrop: async (id) => {
      joinedFirst();
      return computer.connectSharedDrop(id);
    },
    // A phone has no paths: only data travels.
    attachTo: async (machine, files) => {
      joinedFirst();
      if (files.some((file) => "path" in file)) throw new Error("A phone sends files as data only.");
      if (machine === PC_ID) {
        const line = pcLine();
        if (line === null) throw new Error("PC cannot be reached right now.");
        if (line === "copy") throw new Error(onlyRead("PC", false));
        return computer.attachTo(PC_ID, files);
      }
      return computer.attachTo(machine, files);
    },
    sendProject: () => Promise.reject(new Error("A project is copied from a computer. This device has no project folders.")),
    stopSendingProject: async () => undefined,
    readImage: async (thread, path, machine) => {
      if (machine == null || machine === "") throw new Error(PHONE_NO_THREADS);
      joinedFirst();
      if (machine === PC_ID) {
        if (pcLine() !== "machine") throw new Error("PC is off, so its files cannot be shown now.");
        return computer.readImage(thread, path, null);
      }
      return computer.readImage(thread, path, machine);
    },
    // A newer Octet for the phone, as the phone's program gets it from Connect (`src-tauri/src/update.rs`).
    appUpdateHeld: async () => {
      joinedFirst();
      if (connectIs !== "up") throw new Error("Not connected to Connect right now.");
      // (A question to Connect takes a moment.)
      await pause(80);
      return newerThanThePhone(phoneAppKept) ? phoneAppKept : null;
    },
    appUpdateFetch: async () => {
      joinedFirst();
      const version = phoneAppKept;
      if (!newerThanThePhone(version)) throw new Error("Your Connect has no newer Octet for this phone right now.");
      const fails = phoneAppFails;
      phoneAppFails = null;
      phoneAppFetched = null;
      for (let step = 0; step <= 4; step++) {
        if (fails === "gone" && step === 2) {
          throw new Error(
            "The phone app stopped coming from Connect: Not connected to Connect right now. Try again; it goes on where it stopped.",
          );
        }
        page?.appUpdateProgress?.(Math.round((PHONE_APP_SIZE * step) / 4), PHONE_APP_SIZE);
        await pause(150);
      }
      if (fails === "short") {
        throw new Error("The phone app that came from Connect was not the file Connect described, so it was thrown away. Try again.");
      }
      if (fails === "signature") {
        throw new Error(`The Octet ${version} that came from your Connect is not signed by Octet, so it was not installed.`);
      }
      phoneAppFetched = version;
      return version!;
    },
    appUpdateCanInstall: async () => mayInstall,
    // (Notifications switched off in Android's settings meanwhile: the phone turns it off, and says why.)
    stayConnected: async () => {
      if (stayOn && !notificationsAllowed) {
        stayOn = false;
        return { on: false, refused: true };
      }
      return { on: stayOn, refused: false };
    },
    setStayConnected: async (on) => {
      // (Android asks the person first, the first time.)
      await pause(80);
      if (on && !notificationsAllowed) return { on: false, refused: true };
      stayOn = on && phoneJoined !== null;
      return { on: stayOn, refused: false };
    },
    notificationOpened: async () => {
      const given = tap;
      tap = null;
      return given;
    },
    appUpdateInstall: async () => {
      if (phoneAppFetched === null) throw new Error("The update is not on this phone yet. Tap Install again.");
      handedTimes += 1;
      console.info(`Octet ${phoneAppFetched} is handed to Android's installer, which asks the person`);
    },
    ready: async () => undefined,
    // (The phone's program does not know `window_buttons`: the bridge answers that with none.)
    windowFrame: async () => null,
    // A phone's app would go to the background here; the preview only notes that it was asked.
    leaveApp: async () => {
      leftTimes += 1;
      console.info("the phone app goes to the background (Back on the list)");
    },
    openExternal: async (url) => console.info("open on the phone", url),
    record: computer.record,
    microphones: computer.microphones,
    listen: async (given) => {
      page = given;
      // PC's engine speaks to the phone only through the phone's line to it.
      handlers = {
        connected: () => undefined,
        disconnected: () => undefined,
        engineError: () => undefined,
        notify: (batch) => {
          if (pcLine() === "machine") page?.remoteNotify(PC_ID, batch);
        },
        connect: () => page?.connect(phoneInfo()),
        remoteConnected: (machine, version, copy) => {
          if (joinedOk()) lineUp(machine, version, copy);
        },
        remoteDisconnected: (machine, why) => {
          if (joinedOk()) page?.remoteDisconnected(machine, why);
        },
        remoteNotify: (machine, batch) => {
          if (joinedOk()) page?.remoteNotify(machine, batch);
        },
        uploadProgress: (id, sent, size) => page?.uploadProgress(id, sent, size),
      };
    },
    // Nothing else of the program is there on a phone.
    pickFolder: unknown("pick_folder"),
    classifyPaths: unknown("classify_paths"),
    setThreadExtraDirs: unknown("set_thread_extra_dirs"),
    setProjectExtraDirs: unknown("set_project_extra_dirs"),
    moveThreadProject: unknown("thread_move_project"),
    promoteWorktree: unknown("thread_promote_worktree"),
    relocateProject: unknown("project_relocate"),
    createSideThread: unknown("thread_side_create"),
    setThreadDraft: unknown("thread_draft_set"),
    signIn: unknown("sign_in"),
    openFolder: unknown("open_folder"),
    openPath: unknown("open_path"),
    addApiAccount: unknown("add_api_account"),
    addGithubTokenAccount: unknown("add_github_token_account"),
    serverAdd: unknown("server_add"),
    serverUnlock: unknown("server_unlock"),
    pickKeyFile: unknown("pick_key_file"),
    secretAdd: unknown("secret_add"),
    secretSet: unknown("secret_set"),
    secretUnlock: unknown("secret_unlock"),
    secretAskOnce: unknown("secret_ask_once"),
    secretPassphrase: unknown("secret_passphrase"),
    saveTextFile: unknown("save_text_file"),
    saveImage: unknown("save_image"),
    copyImage: unknown("copy_image"),
    saveScreenshot: unknown("save_screenshot"),
    showScreenshot: unknown("show_screenshot"),
    openAttached: unknown("open_attached"),
    clipboardText: unknown("clipboard_text"),
    saveAttachment: unknown("save_attachment"),
    pickFiles: unknown("pick_files"),
    saveMcpServer: unknown("save_mcp_server"),
    removeMcpServer: unknown("remove_mcp_server"),
    onFileDrop: unknown("on_file_drop"),
    updateCheck: unknown("update_check"),
    updateInstall: unknown("update_install"),
    uninstall: unknown("uninstall"),
    voiceModels: unknown("voice_models"),
    voiceDownload: unknown("voice_download"),
    voiceCancelDownload: unknown("voice_cancel_download"),
    voiceRemove: unknown("voice_remove"),
    voiceTranscribe: unknown("voice_transcribe"),
    voiceCloudModels: unknown("voice_cloud_models"),
    voiceTranscribeCloud: unknown("voice_transcribe_cloud"),
    voiceStop: unknown("voice_stop"),
    onVoiceDownload: unknown("on_voice_download"),
  };
}

/** The phone's device id, and what it is called, in the pretend Connect (`?phone`). */
export const MOCK_PHONE = "d_phone2b6n0wt";
export const MOCK_PHONE_NAME = "Sam's phone";
/** What the phone's program says to a request that names no machine. */
const PHONE_NO_THREADS = "This device runs no threads itself.";
const PHONE_NOT_JOINED = "This phone has not joined a Connect.";
