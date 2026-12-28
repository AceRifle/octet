// The engine's vocabulary, as it travels as JSON. This mirrors
// `crates/octet-core` (proto.rs, model.rs, event.rs): the app talks to the
// engine in exactly the terms the terminal window does.
//
// The engine only ever adds to this vocabulary, so everything here tolerates
// things it does not know: unknown events are skipped, missing fields have
// defaults.

export interface Target {
  provider: string;
  model: string;
  effort?: string | null;
  options?: Record<string, unknown>;
}

export type PermissionMode = "ask" | "accept_edits" | "plan" | "full_auto";
export type ThreadStatus = "idle" | "running" | "waiting_approval" | "error";
export type ApprovalDecision = "allow" | "allow_session" | "deny";
export type StopReason = "completed" | "interrupted" | "failed";
/** `overloaded`: the service is too busy for now; `offline`: it could not be reached. (A newer engine's kind reads as `other`.) */
export type ErrorKind = "limit" | "auth" | "backend" | "overloaded" | "offline" | "other";

/** Why a thread waits to carry on by itself. */
export type WaitReason = "limit" | "overloaded" | "offline" | "signed_out";

/** A thread waiting to carry on by itself, after a limit, a busy service or a lost connection. */
export interface Waiting {
  reason: WaitReason;
  /** When it carries on. Missing: when the connection is back (`offline`). */
  until?: string | null;
  since: string;
  /** The how-manyeth time it carries on by itself since the user's last message (1 to 4). */
  attempt: number;
  /** The line the thread says about it, in plain words. */
  message: string;
  /** Whether Octet carries on automatically when the wait ends. Missing: `true`. */
  auto_continue?: boolean;
}

/** How long Octet waits at most for a limit to reset. */
export type LongestWait = "six_hours" | "one_day" | "no_limit";

/** Where a thread works: `auto` until its first message decides. */
export type Isolation = "auto" | "folder" | "copy";

/** A thread's own copy of its project, on a branch of its own. */
export interface Workspace {
  /** The folder the thread works in, inside the copy. */
  path: string;
  /** The top folder of the copy. */
  root: string;
  branch: string;
  /** The commit the copy started from. */
  base: string;
  /** The top folder of the repository the copy was made from. */
  repo: string;
}

/** A sub-agent delegated onto another computer in Octet Connect, tracked on its local parent thread. */
export interface RemoteHelper {
  machine_id: string;
  machine_name: string;
  thread_id: string;
  agent?: string | null;
  title?: string;
}

export interface ThreadMeta {
  id: string;
  title: string;
  project_dir: string;
  target: Target;
  account: string | null;
  permission: PermissionMode;
  status: ThreadStatus;
  /**
   * The AI's question with choices waits for an answer (capability
   * `questions`): the status is `waiting_approval` as for an OK, and this
   * tells the two apart in the list without the thread's history. Left out
   * otherwise, and by an engine from before.
   */
  asks_question?: boolean;
  archived: boolean;
  parent: string | null;
  profile: string | null;
  agent: string | null;
  read_only: boolean;
  created_at: string;
  updated_at: string;
  /** Missing from an older engine: read as `auto`. */
  isolation?: Isolation;
  /** Set once the thread has its own copy. Missing or `null`: it works in the project folder. */
  workspace?: Workspace | null;
  /** Kept at the top of the thread list. Missing from an older engine: not pinned. */
  pinned?: boolean;
  /** The automation that started this thread, by its id. Missing or `null`: a person did. */
  automation?: string | null;
  /** Something happened here that nobody has looked at yet. Missing from an older engine: not so. */
  unread?: boolean;
  /** How the most recent completed turn ended (`completed`, `interrupted`, `failed`). */
  last_stop?: StopReason | null;
  /** The thread waits to carry on by itself (capability `carry_on`). Missing: it does not. */
  waiting?: Waiting | null;
  /** How many times it carried on by itself since the user's last message. Missing: none. */
  carried_on?: number;
  /** The title is still Octet's own (from the first message, or written by a small model), not one the user gave it. Missing: it is not. */
  title_auto?: boolean;
  /** Started without a project folder: `project_dir` is an empty folder of its own (`<octet home>/chats/<id>`). Missing: it has a project. */
  no_project?: boolean;
  /** Extra folders linked to this thread as read context (capability `extra_dirs`). Missing: none. */
  extra_dirs?: string[];
  /** If this thread is a read-only side question opened beside another thread, the parent thread's ID. */
  side_of?: string | null;
  /** Last copied sequence number from the parent thread's history, separating background context from side Q&A. */
  side_history_seq?: number | null;
  /** Alerts for this thread are muted (capability `alert_controls`). Missing from an older engine: not muted. */
  muted?: boolean;
  /** Primary row target this Model Profile thread failed over from due to rate limits. */
  failed_over_from?: Target | null;
  /** When the most recent completed turn finished (ISO 8601). Cleared on compaction or clear. */
  last_turn_completed_at?: string | null;
  /** Set while the thread is compacting (ISO 8601 start time). Cleared when compaction ends. */
  compacting_since?: string | null;
  /** Sub-agents delegated onto other computers in Octet Connect (capability `remote_delegate`). Missing: none. */
  remote_helpers?: RemoteHelper[];
}

/**
 * When an automation runs: every so many minutes (at least 5), or at a time
 * of day in this computer's time on the given days (1 = Monday … 7 = Sunday;
 * none = every day).
 */
export type Schedule =
  | { kind: "every"; minutes: number }
  | { kind: "daily"; hour: number; minute: number; days?: number[] }
  | { kind: "once"; at: string };

/** A message Octet sends by itself on a schedule, in a new thread each time. */
export interface Automation {
  /** Empty for one that does not exist yet: the engine makes the id. */
  id: string;
  name: string;
  /** What to do. May start with `/name` (a skill or one of the user's commands). */
  prompt: string;
  project_dir: string;
  /** Missing or `null`: the default for new threads. */
  target?: Target | null;
  /** A Model Profile instead of a model. */
  profile?: string | null;
  /** Missing or `null`: ask every time. */
  permission?: PermissionMode | null;
  /** `auto` (also when missing): its own copy when the project is in git. */
  isolation?: Isolation;
  schedule: Schedule;
  enabled: boolean;
  last_run?: string | null;
  /** The thread of the last run. */
  last_thread?: string | null;
  /** Filled in by the engine. */
  next_run?: string | null;
  /** Reuse the same thread on each run, clearing the conversation first. */
  reuse_thread?: boolean;
  /** Reused thread's ID once created (when `reuse_thread` is true). */
  thread_id?: string | null;
  /** Optional reasoning effort override for this automation (e.g. "low", "medium", "high"). */
  effort?: string | null;
  /** Why the latest run was skipped or failed, if any. */
  last_error?: string | null;
  /** Optional shell command run before launching a scheduled run; non-zero exit skips at 0 tokens. */
  gate_command?: string | null;
  /** When true, a reply ending with `OCTET_QUIET` stays unread=false, archived (unless reused), and silent. */
  quiet_if_unchanged?: boolean;
  /** When true, pin the latest run's thread and unpin prior threads of this automation. */
  single_pin?: boolean;
  /** When true (for a specific model target), auto-upgrade to the newest model in the same family. */
  follow_model?: boolean;
  /** When a scheduled run was last skipped at 0 tokens by `gate_command`. */
  last_gate_skipped_at?: string | null;
}

/** One changed file. `status` is `added`, `modified`, `deleted` or `renamed`. */
export interface FileChange {
  path: string;
  status: string;
}

/** What a thread changed, for review. */
export interface DiffView {
  files: FileChange[];
  /** The changes in the usual diff format. Cut short when very large. */
  patch: string;
  truncated?: boolean;
  /** The folder the thread works in. */
  work_dir: string;
  /** The thread's branch, when it has its own copy. */
  branch?: string | null;
  base?: string | null;
  /** Some of what is in the folder is not committed yet. */
  uncommitted?: boolean;
  /** The thread's steps, oldest first (capability `step_changes`). Missing: none, or an older engine. */
  steps?: DiffStep[];
  /** The first and last step shown (their `seq`), when only some steps are. */
  from?: number | null;
  to?: number | null;
  /** Why the thread has no steps to show one by one, as a sentence for the user. Only when `steps` is empty. */
  no_steps?: string | null;
}

/** One step of a thread: one of the user's messages and the work on it, up to the next one. */
export interface DiffStep {
  /** The `seq` of the user's message that began it: what `diff`'s `from`/`to` (and `rewind`) take. */
  seq: number;
  /** Which of the user's messages it was, counting from 1. */
  number: number;
  /** The message's first line. */
  text: string;
  ts: string;
  /** Some file changed in it. */
  changed: boolean;
}

export interface QueuedMessage {
  id: number;
  /** What the user typed. */
  text: string;
  /** What the AI is given instead, when that differs: a `/name` written out in full. */
  prompt?: string | null;
  /** The files that go with it. Missing from an older engine: none. */
  attachments?: Attachment[];
  /** Octet's own message, carrying on by itself. Missing: the user's. */
  by_octet?: boolean;
  /** When the message was put in the queue (ISO 8601). Missing from older engines/queues. */
  queued_at?: string | null;
  /** Hold this queued message until both the main thread and all active child sub-agents finish (capability `hard_queue`). */
  wait_for_helpers?: boolean;
}

/** A file that goes with a message. `kind` is decided from the file's extension. */
export interface Attachment {
  /** Where the file is, as an absolute path. */
  path: string;
  /** The file's name, for showing. */
  name: string;
  kind: "image" | "file";
}

/**
 * A tool server ("MCP server"): a program, or a web address, that gives the AI
 * extra tools. The values of its environment and headers are never sent here.
 */
export interface McpServerInfo {
  name: string;
  /** The user's own, or written down in the project's `.mcp.json`. */
  source: "user" | "project";
  kind: "stdio" | "http";
  /** The command line, or the address. */
  summary: string;
  /** The names of the values it is given; never the values. */
  env_keys: string[];
  enabled: boolean;
  /** A project's server that is not started until the user allows that project's file. */
  needs_trust: boolean;
  /** Start this stdio server immediately instead of waiting for the first tool call. */
  eager?: boolean;
}

export interface Usage {
  input_tokens: number;
  output_tokens: number;
  context_used?: number | null;
  context_window?: number | null;
  cost_usd?: number | null;
}

export interface ThreadDraft {
  text: string;
  updated_at: string;
}

export interface ThreadSnapshot {
  meta: ThreadMeta;
  queue: QueuedMessage[];
  usage: Usage | null;
  /** The queue waits for the user after a stop, a failure or a restart (capability `queue_held`); `resume_queue` or a new message lets it go on. Missing from an older engine: not held. */
  queue_held?: boolean;
  /** Unsent composer draft synced across devices (capability `draft_sync`). */
  draft?: ThreadDraft | null;
}

export interface RateWindow {
  name: string;
  used_percent: number | null;
  resets_at: string | null;
}

export interface AccountSpend {
  used?: number | null;
  limit?: number | null;
  remaining?: number | null;
  currency?: string;
  period?: string | null;
}

export interface Account {
  id: string;
  provider: string;
  kind: "subscription" | "api_key";
  label: string;
  identity: string | null;
  usage: RateWindow[];
  /** Spend or balance reported for an API-key account. Missing: not reported, or an engine from before. */
  spend?: AccountSpend | null;
  exhausted_until: string | null;
  paused: boolean;
  created_at: string;
  /** The service's address, for an API key of a compatible service. Missing from an older engine. */
  base_url?: string | null;
  /** When the service said the account's limit resets. Missing: it did not say, or it is not out. */
  limit_resets_at?: string | null;
  /** A Codex account: whether it shares its conversations with the other Codex accounts on this computer (capability `codex_shared`). Missing: another kind of account, the only Codex account on this computer (nothing is shown then), or an engine from before. */
  sharing?: CodexSharing | null;
  /** When its limits were last read, by a thread or a check (capability `usage_check`). Missing: never. */
  usage_checked_at?: string;
  /** A check without a thread can ask for this account (capability `usage_check`). Missing: it cannot. */
  usage_check?: boolean;
  /** The name of the account's plan as its program last named it while a thread ran (Antigravity: "Google AI Pro"). Missing: not known, or an engine from before. */
  plan?: string | null;
  /** The last usage check found nobody signed in to this account's program (the login expired or was signed out). Missing: not signed out, or an engine from before. */
  signed_out?: boolean;
  /** The last usage check a window asked for got no reading from this account's program (capability `usage_check`). Shown only. Missing: false. */
  usage_check_failed?: boolean;
}

/** Whether a Codex account shares its conversations (`Account::sharing`); `why` is the end of a sentence. */
export type CodexSharing = { state: "shared" } | { state: "apart"; why: string };

export interface Profile {
  alias: string;
  rows: Target[];
  /** `null`: every account may be used. */
  accounts: string[] | null;
}

export interface AgentInfo {
  name: string;
  description: string;
  model: string | null;
  effort: string | null;
  read_only: boolean;
  source: string;
  /** Optional file-match glob patterns restricting when this specialist agent applies. Missing or empty: applies to any files. */
  paths?: string[];
  model_setting: string | null;
  /** Octet comes with one of this name (capability `library_edit`). Missing: it does not. */
  builtin?: boolean;
  /** The person's own replaces Octet's of this name. Missing: it does not. */
  changed?: boolean;
}

/** An agent, a skill or a command (capability `library_edit`). */
export type LibraryKind = "agent" | "skill" | "command";

/** What an agent's file says besides its words (`library_item.agent`). */
export interface LibraryAgent {
  /** `provider/model`, `profile/name`, or `null` for the thread's own. */
  model: string | null;
  effort: string | null;
  read_only: boolean;
}

/** One agent, skill or command as its file has it (`library_read`, `library_save`). */
export interface LibraryItem {
  kind: LibraryKind;
  name: string;
  description: string;
  /** Its instructions (a command: what the AI is asked). */
  body: string;
  source: "built-in" | "user" | "project";
  /** Octet comes with one of this name. */
  builtin: boolean;
  /** The person's own replaces Octet's of this name. */
  changed: boolean;
  agent?: LibraryAgent;
}

/** Octet's own that the person removed, by kind (`Settings::removed_builtins`). */
export interface RemovedBuiltins {
  agents?: string[];
  skills?: string[];
  commands?: string[];
}

/** A skill: instructions for one kind of work, which the AI loads when the work calls for it. */
export interface SkillInfo {
  name: string;
  description: string;
  /** Where it comes from: `built-in`, `user` or `project`. */
  source: string;
  /** Switched on (the default) or off in settings. */
  enabled?: boolean;
  /** One of the user's own skills that is not shared with their other machines: its folder is over the limits of a shared skill. Missing: it is not. */
  too_big_to_share?: boolean;
  /** Octet comes with one of this name (capability `library_edit`). Missing: it does not. */
  builtin?: boolean;
  /** The person's own replaces Octet's of this name. Missing: it does not. */
  changed?: boolean;
}

/** Something the user can type as `/name` in front of a message. */
export interface CommandInfo {
  name: string;
  description: string;
  /** `skill` or `command`. */
  kind: string;
  /** Where it comes from: `built-in`, `user` or `project`. Missing from an older engine. */
  source?: string;
  /** Octet comes with one of this name (capability `library_edit`). Missing: it does not. */
  builtin?: boolean;
  /** The person's own replaces Octet's of this name. Missing: it does not. */
  changed?: boolean;
}

export interface ModelOption {
  key: string;
  label: string;
  description: string;
}

export interface ModelInfo {
  id: string;
  name: string;
  description: string;
  efforts: string[];
  default_effort: string | null;
  options: ModelOption[];
  is_default: boolean;
}

export interface ProviderCatalog {
  provider: string;
  name: string;
  models: ModelInfo[];
}

export type AlertKind = "finished" | "approval" | "failed" | "out_of_usage" | "notice";

export interface AlertPrefs {
  finished: boolean;
  approval: boolean;
  failed: boolean;
  out_of_usage: boolean;
  quiet_at_desktop: boolean;
}

export interface Settings {
  failover: boolean;
  notifications: boolean;
  /** Which alert kinds to send and whether to pause phone alerts while active at this computer (capability `alert_controls`). Shared. */
  alert_prefs?: Partial<AlertPrefs>;
  keep_awake: boolean;
  /** Only keep the computer awake while plugged into AC power. Shared. Missing: off. */
  keep_awake_on_ac_only?: boolean;
  sub_agents: boolean;
  agent_models: Record<string, string>;
  /** Skills that are switched off, by name. Missing from an older engine: none. */
  disabled_skills?: string[];
  /** Give every AI Octet's working rules. Missing from an older engine: read as on. */
  house_rules?: boolean;
  /** Octet's own agents, skills and commands the person removed (capability `library_edit`). Missing: none. */
  removed_builtins?: RemovedBuiltins;
  /** Tool servers that are switched off, by name. Missing from an older engine. */
  disabled_mcp_servers?: string[];
  /** Project folders whose own tool servers may be started. Missing from an older engine. */
  trusted_mcp_projects?: string[];
  /** Start Octet's engine when the user signs in to the computer. Missing from an older engine: off. */
  start_with_computer?: boolean;
  /** Keep the engine running when nothing is going on. Missing from an older engine: off. */
  stay_on?: boolean;
  /** How dictation is set up. Missing from an older engine. */
  voice?: Voice;
  /** What the user's other devices may do on this computer through Octet Connect. Missing from an older engine: everything. */
  connect?: ConnectAccess;
  /** Tool servers of the user's own list that stay on this computer (by name): not shared with the user's other machines. Per machine. Missing: none. */
  local_mcp_servers?: string[];
  /** Where projects are cloned to when no folder is named, and where choosing a folder starts. Missing: `projects` in the home folder. Per machine. */
  projects_dir?: string | null;
  /** The set-up commands the user allowed, by the project's top folder, each as the text that was allowed. Per machine. Missing: none. */
  trusted_setup?: Record<string, string>;
  /** Refuse a short list of commands that are never meant (the guard). Shared. Missing from an older engine: on. */
  guard?: boolean;
  /** Wait for a limit to reset, a busy service or a lost connection, and carry on by itself. Shared. Missing from an older engine: on. */
  wait_for_reset?: boolean;
  /** How long it waits at most for a limit to reset. Shared. Missing from an older engine: a day. */
  longest_wait?: LongestWait;
  /** A small model of the thread's own account writes thread names and suggests commit messages (capability `written_texts`). Shared. Missing from an older engine: on. */
  written_names?: boolean;
  /** Going back or forking at a point on Claude Code keeps its own memory (capability `claude_keeps_memory`). Per machine, never shared. Missing from an older engine: off. */
  claude_keeps_memory?: boolean;
  /** The Codex accounts on this computer share their conversations (capability `codex_shared`). Per machine, never shared. Missing from an older engine: on. */
  codex_shared?: boolean;
  /** Octet looks for new versions of the AI programs (capability `provider_updates`). Shared. Missing from an older engine: on. */
  provider_updates?: boolean;
  /** Automatically update idle AI programs (Claude Code, Codex) once a new release has been out for 24 hours. Opt-in (false by default). Shared. */
  auto_update_providers?: boolean;
  /** Keep Octet itself up to date automatically on this computer (capability `self_update`). Per machine, never shared. Missing from an older engine: on. */
  auto_update?: boolean;
  /** Extra folders linked to a project as read context, keyed by project folder path (capability `extra_dirs`). Per machine, never shared. */
  project_extra_dirs?: Record<string, string[]>;
  /** Automatically compact a thread once context reaches this fullness percentage (50..=95). Null/missing = off. Shared. */
  auto_compact_percent?: number | null;
  /** Per-provider overrides for auto-compact fullness (null = off, number = 50..=95). Shared. */
  auto_compact_by_provider?: Record<string, number | null>;
  /** Play a short chime when a thread finishes an answer (capability `synced_app_settings`). Shared. Missing: on. */
  finish_sound?: boolean;
  /** While the AI is working, Enter steers and Ctrl+Enter queues (capability `synced_app_settings`). Shared. Missing: off. */
  enter_steers?: boolean;
  /** Custom keyboard shortcut overrides (`id -> combo` or `null` for unassigned; capability `synced_app_settings`). Shared. */
  shortcuts?: Record<string, string | null>;
  /** How file diffs are laid out (`inline` or `split`; capability `synced_app_settings`). Shared. Missing: inline. */
  diff_layout?: "inline" | "split";
  /** How the sidebar thread list is ordered (`latest` or `project`; capability `synced_app_settings`). Shared. Missing: latest. */
  list_arrange?: "latest" | "project";
  /** Whether archived threads are shown in the sidebar (capability `synced_app_settings`). Shared. Missing: off. */
  show_archived?: boolean;
  /** Whether thread search includes archived threads (capability `synced_app_settings`). Shared. Missing: off. */
  search_archived?: boolean;
  /** Languages spoken for dictation (short codes like `en`, `sv`; capability `synced_app_settings`). Shared. */
  voice_languages?: string[];
  /** Interrupt running tools immediately when steering a Claude Code turn instead of queuing until the current step finishes. Shared. */
  fast_steer?: boolean;
  /** Named model tiers for sub-agents (`tier/<name>` -> `profile/<alias>` or `provider/model`). Shared. */
  router_tiers?: Record<string, string>;
  /** Automatically return a failed-over Model Profile thread to row 0 once its primary account's limit resets (+60s grace). Shared. */
  failover_return_to_primary?: boolean;
  /** Shared setting names that this computer keeps locally instead of syncing through Connect. Strictly per-machine. */
  local_setting_overrides?: string[];
  /** Automatic GitHub account selection by lowercased GitHub owner/org name (`owner -> github_account_id`). Shared. */
  github_owner_rules?: Record<string, string>;
  /** Default model/effort target for opening new side questions (`null`/omitted falls back to parent thread). Shared. */
  side_question_target?: Target | null;
  /** Starred/favorite model keys (`"provider/model"`, max 32) floated to top of model picker. Shared. */
  favorite_models?: string[];
  /** Resize pasted/dropped images larger than 2048px on the longest edge before sending. Shared. */
  resize_images?: boolean;
  /** Clean up dictated grammar, punctuation and technical terms with a small model (capability `voice_cleanup`). Shared. Missing: off. */
  voice_cleanup?: boolean;
  /** Allow AI threads to control approved desktop windows on this computer (capability `computer_use`). Opt-in (`false` by default). Per machine, never shared. */
  computer_use?: boolean;
  /** Allow Computer Use actions to be triggered or steered remotely over Octet Connect on this computer (capability `computer_use`). Opt-in (`false` by default). Per machine, never shared. */
  computer_use_remote?: boolean;
  /** Desktop confinement mode used for Computer Use on this computer (capability `computer_use`). Per machine, never shared. */
  computer_use_mode?: ComputerMode;
  /** App names or executables excluded from Computer Use on this computer (capability `computer_use`). Per machine, never shared. */
  computer_excluded_apps?: string[];
  /** Experimental: load tools on demand for API-key accounts (capability `tool_search`). Opt-in (`false` by default). Shared. */
  tool_search_api?: boolean;
  /** Experimental: always defer MCP tools in Claude Code via `ENABLE_TOOL_SEARCH=true` (capability `tool_search`). Opt-in (`false` by default). Shared. */
  claude_tool_search?: boolean;
  /** Experimental: on-demand tool gateway for Codex and ACP AI programs (capability `tool_search`). Opt-in (`false` by default). Shared. */
  mcp_tool_gateway?: boolean;
}

/** Local paths split into existing files and existing folders. */
export interface ClassifiedPaths {
  files: string[];
  dirs: string[];
}

/** What a suggestion is for: a commit message, or a pull request's title and text. */
export type Proposal = "commit" | "pull_request";

/** What other devices may do on a computer through Octet Connect: all of it, reading only, or nothing (only a copy of its conversations is kept). */
export type ConnectAccess = "everything" | "look" | "copy";

/** How dictation is set up. The sound itself never comes near the engine. */
export interface Voice {
  /** The speech model to use (the `id` of a `SpeechModel`); missing: none chosen yet. */
  model?: string | null;
  /** The language spoken, as a short code (`en`, `sv`); missing: work it out from the sound. */
  language?: string | null;
  /** Names and terms the writer should know. */
  words: string[];
}

/**
 * A speech model on Octet's list, and whether it is on this computer. From
 * the program around the page (`voice_models`), not from the engine.
 */
export interface SpeechModel {
  id: string;
  name: string;
  /** One plain sentence for the person choosing. */
  about: string;
  /** How large the download is. */
  bytes: number;
  /** The licence it is given out under, as its makers name it. */
  licence: string;
  /** The languages it writes, as short codes. */
  languages: string[];
  /** Whether it can work out the language from the sound. */
  detects: boolean;
  /** How many words in a hundred it gets wrong, per language, where that was measured. */
  wrong: Record<string, number>;
  /** How many seconds 30 seconds of speech take on a reference computer. */
  seconds: number;
  downloaded: boolean;
  /** How many bytes an unfinished download has fetched. */
  partly: number;
}

/** A speech model a service on the internet offers (`voice_cloud_models`). */
export interface CloudSpeechModel {
  id: string;
  name: string;
}

/** How far the download of a speech model has come (`octet:voice-download`). */
export interface VoiceDownload {
  id: string;
  have: number;
  of: number;
}

/**
 * What to show the person who is signing in to a subscription (the answer to
 * `sign_in_start`). The provider's own program does the sign-in; nothing here
 * is kept.
 */
export interface SignInStep {
  id: string;
  provider: string;
  /** The provider's page, to open on any device. */
  address?: string | null;
  /** The page in the form that only works in a browser on the machine the engine runs on. */
  local_address?: string | null;
  /** The provider's program opens that machine's browser by itself. */
  opened?: boolean;
  /** The page at `address` shows a code, to be sent with `sign_in_code`. */
  wants_code?: boolean;
  /** A code to type in on the page at `address`. */
  show_code?: string | null;
  /**
   * The page at `address` ends by showing a code to paste back (Antigravity's
   * Google page), not by sending the browser back to the program.
   */
  ends_with_code?: boolean;
  /**
   * The sign-in was to go without a code (`sign_in_start.code_free`) and
   * gives one after all: one sentence saying why.
   */
  why_code?: string | null;
}

export interface Defaults {
  target: Target;
  account: string | null;
  permission: PermissionMode;
  profile: string | null;
  /** Where new threads with a project folder work unless told otherwise. Missing from an older engine. */
  isolation?: Isolation;
}

export type EventKind =
  /** `by_octet`: Octet's own message, carrying on by itself. `from_thread`/`from_title`: sent by another thread via `thread_send`. */
  | {
      type: "user_message";
      text: string;
      steer?: boolean;
      attachments?: Attachment[];
      by_octet?: boolean;
      from_thread?: string | null;
      from_title?: string | null;
    }
  | { type: "assistant_delta"; text: string }
  | { type: "reasoning_delta"; text: string }
  | { type: "assistant_message"; text: string }
  | { type: "reasoning"; text: string }
  | { type: "tool_call"; id: string; name: string; input?: unknown }
  | { type: "tool_result"; id: string; output?: string; is_error?: boolean }
  | { type: "approval_request"; id: string; tool: string; summary: string; detail?: unknown }
  | { type: "approval_resolved"; id: string; decision: ApprovalDecision }
  | { type: "turn_started"; target: Target; account?: string | null }
  | { type: "turn_completed"; stop: StopReason; usage?: Usage | null }
  /** `lasting`: a limit that does not pass by itself (no credit left). */
  | { type: "error"; message: string; kind?: ErrorKind; lasting?: boolean }
  | { type: "rate_limit" }
  | { type: "backend_session" }
  | { type: "target_changed"; target: Target }
  | { type: "account_changed"; account?: string | null }
  | { type: "info"; text: string }
  /** The files were recorded just before the AI started on the user message stored at `message_seq`. */
  | { type: "checkpoint"; commit: string; message_seq: number }
  /**
   * The thread went back to just before the event `to_seq`: every event with
   * `to_seq <= seq < (this event's seq)` is undone. Nothing leaves the log.
   */
  | { type: "rewound"; to_seq: number; files?: boolean }
  /**
   * A new conversation starts here (`clear`; capability `clear`): drawn as a
   * divider, "New conversation from here". An `info` with `CLEARED_TEXT`
   * follows it, for windows that do not know this kind.
   */
  | { type: "cleared" }
  /**
   * The conversation was compacted (`compact`, or a vendor's own automatic
   * compaction): drawn as a divider, with an expandable summary when `summary`
   * is present. An `info` with `COMPACTED_TEXT` follows it for older windows.
   */
  | { type: "compacted"; summary?: string }
  /**
   * Where the user message stored at `message_seq` stood in the vendor's own
   * conversation (Claude Code), for going back or forking inside it. Not shown.
   */
  | { type: "session_point"; message_seq: number; key: string; session_id: string; before?: string; after?: string }
  /** How the next turn picks the vendor's conversation up after going back or forking. Not shown. */
  | { type: "session_cut"; key: string; session_id?: string; at?: string; whole?: boolean }
  /** The account's limits as the running program gave them. Never stored, not shown in the thread. */
  | { type: "usage_windows"; windows: RateWindow[] }
  /** The name of the account's plan as the running program gave it (kept on the account as `plan`). Never stored, not shown in the thread. */
  | { type: "plan"; name: string }
  /** A standing fact about how the thread runs here: shown aside (`threadNotes`), never as a row of the conversation. */
  | { type: "note"; text: string }
  /**
   * The AI asks the person one to four questions with choices (capability `questions`):
   * shown in the panel above the message box until its `question_resolved` comes.
   */
  | { type: "question_request"; id: string; questions: AskedQuestion[] }
  /** The questions were answered, or closed without an answer (`dismissed`, with no answers). */
  | { type: "question_resolved"; id: string; answers: QuestionAnswer[]; dismissed: boolean }
  /** A delegated sub-agent never started or stayed silent for the watchdog limit (default 10 minutes). */
  | { type: "helper_silent"; child: string; title: string; silent_secs: number; started: boolean }
  /** A non-blocking mid-turn notice sent by the AI (`notify_user` tool). */
  | { type: "agent_notice"; title: string; text: string; urgent?: boolean };

/** One of the AI's questions (the contract of the questions with choices). */
export interface AskedQuestion {
  id: string;
  /** A short label; may be "". */
  header: string;
  /** Markdown. */
  question: string;
  /** 0 to 9; none: the answer is typed. */
  options: QuestionOption[];
  /** Several options may be chosen. */
  multiple: boolean;
  /** A typed answer is allowed (always, when there are no options). */
  other: boolean;
}

export interface QuestionOption {
  label: string;
  description?: string;
  /** Markdown shown under the option. */
  preview?: string;
}

/** The answer to one question: the chosen labels in the options' order, and what was typed ("" when nothing). */
export interface QuestionAnswer {
  id: string;
  labels: string[];
  text: string;
}

export interface OctetEvent {
  seq?: number | null;
  ts: string;
  /** A kind this build does not know has a `type` outside the list above. */
  kind: EventKind;
}

export type Request =
  | {
      thread_create: {
        project_dir: string;
        target?: Target | null;
        account?: string | null;
        permission?: PermissionMode | null;
        title?: string | null;
        profile?: string | null;
        isolation?: Isolation | null;
      };
    }
  | { thread_list: { include_archived: boolean } }
  | { thread_subscribe: { thread: string; from_seq: number } }
  | { thread_unsubscribe: { thread: string } }
  /** `attachments`: absolute paths of files that exist; left out when there are none. */
  | { send: { thread: string; text: string; attachments?: string[]; wait_for_helpers?: boolean } }
  | { steer: { thread: string; queue_id?: number | null; text?: string | null; attachments?: string[] } }
  | { dequeue: { thread: string; queue_id: number } }
  /** Let a held queue go on (capability `queue_held`). Refused when nothing is held. */
  | { resume_queue: { thread: string } }
  /** Change the text of a message that is still queued; its files stay (capability `queue_edit`). Refused once it has been sent. */
  | { edit_queued: { thread: string; queue_id: number; text: string } }
  | { interrupt: { thread: string } }
  | { thread_force_stop: { thread: string } }
  /** Carry on now, without waiting (capability `carry_on`). */
  | { continue_now: { thread: string } }
  /** Do not carry on by itself (capability `carry_on`). */
  | { cancel_wait: { thread: string } }
  /** Toggle whether a waiting thread carries on automatically when its wait ends (capability `wait_auto_continue`). */
  | { set_wait_auto_continue: { thread: string; auto_continue: boolean } }
  | { approve: { thread: string; approval_id: string; decision: ApprovalDecision } }
  /**
   * Answer the AI's open question `question_id` (capability `questions`), or close it
   * without an answer (`dismissed: true`, `answers: []`). Sorted as `approve` is.
   */
  | { answer: { thread: string; question_id: string; answers: QuestionAnswer[]; dismissed: boolean } }
  | { set_target: { thread: string; target: Target } }
  | { set_account: { thread: string; account: string | null } }
  | { set_permission: { thread: string; mode: PermissionMode } }
  | { rename: { thread: string; title: string } }
  | { archive: { thread: string; archived: boolean } }
  /**
   * Delete a thread for good (capability `thread_delete`): its whole record,
   * its sub-agents' threads, a no-project thread's own folder. A working
   * thread is stopped first. `worktree`: also remove its own copy of the
   * project, when no other thread uses it (the branch always stays).
   */
  | { thread_delete: { thread: string; worktree: boolean } }
  /** What deleting a thread would take with it, to ask about (capability `thread_delete`). */
  | { thread_delete_look: { thread: string } }
  /** Set the extra context folders linked to a thread (capability `extra_dirs`). */
  | { thread_extra_dirs_set: { thread: string; dirs: string[] } }
  /** Set the extra context folders linked to a project (capability `extra_dirs`). */
  | { project_extra_dirs_set: { project_dir: string; dirs: string[] } }
  /** Move an idle thread (without its own git worktree copy) to another project folder (capability `project_relocate`). */
  | { thread_move_project: { thread: string; project_dir: string } }
  /** Move an idle folder-mode thread into its own git worktree copy (capability `promote_worktree`). */
  | { thread_promote_worktree: { thread: string } }
  /** Re-point a project whose folder moved on disk from `from` to `to` (capability `project_relocate`). */
  | { project_relocate: { from: string; to: string } }
  /** The projects of this computer, answered `{ projects }` (capability `project_pages`). */
  | { project_list: Record<string, never> }
  /**
   * Name or pin a project, recording its folder if it was not (capability
   * `project_pages`); answered with the new list `{ projects }`. `dir`: the
   * folder's full path. `name`: trimmed, at most 80 characters; "" (or only
   * spaces) takes the name away; left out, it stays. `pinned`: left out, it stays.
   * `check` (capability `project_merge`): the command run in the project folder
   * after a Merge all that merged at least one thread and did not stop;
   * trimmed, at most 500 characters; "" takes it away; left out, it stays.
   */
  | { project_set: { dir: string; name?: string | null; pinned?: boolean | null; check?: string | null } }
  /**
   * Remove a project: every thread of its folder is deleted as `thread_delete`
   * with `worktree` deletes it (archived ones and sub-agents too); without
   * `files` the folder and its files are never touched. Answered with the new
   * list `{ projects }` once the threads are gone (capability `project_pages`).
   * `files` (capability `project_files`): the folder is deleted for good too,
   * after the threads, when the engine may delete it (`files_removable`);
   * otherwise refused before anything is touched. Left out when not ticked.
   */
  | { project_remove: { dir: string; files?: boolean } }
  /**
   * A project's branch and its threads together, answered `{ project_work }`;
   * from then on this connection is told `{ project_work: { dir, work } }`
   * after a commit, an update, a merge, a Merge all, a push, or the end of a
   * turn of one of its threads (capability `project_merge`).
   */
  | { project_work: { dir: string } }
  /**
   * Bring the project's work (the branch the project folder is on) into the
   * thread's own copy (`git merge --no-edit <branch>`), answered `{ done }`.
   * When files clash it is undone and refused, unless `leave_open`: then the
   * combining stays open in the copy and the answer is `{ clash: { files } }`
   * (capability `project_merge`).
   */
  | { thread_update: { thread: string; leave_open?: boolean } }
  /** Undo the combining left open in the thread's copy (`git merge --abort`), answered `{ done }` (capability `project_merge`). */
  | { thread_update_undo: { thread: string } }
  /**
   * Merge the project's threads into its branch one after the other, answered
   * `{ merged_all }`: `threads` in that order, or, left out, every thread with
   * something to merge, the one last active longest ago first. Stops at the
   * first that clashes or fails (capability `project_merge`).
   */
  | { project_merge_all: { dir: string; threads?: string[] | null } }
  /** Push the project's branch to `origin` (`git push --set-upstream origin <branch>`), answered `{ done }` (capability `project_merge`). */
  | { project_push: { dir: string } }
  /**
   * Bring in what the branch the project's branch follows has gained, forward
   * only (`git merge --ff-only`), after a fetch as the project's GitHub
   * account; answered `{ done: { text } }` ("Brought in 3 commits from
   * GitHub.", "Nothing new on GitHub to bring in."). Refused with changes not
   * committed, and when both sides have new work (capability `github_accounts`).
   */
  | { project_pull: { dir: string } }
  /**
   * The GitHub accounts, answered `{ github_accounts }`; from then on this
   * connection is told `{ github_accounts }` of every change (capability
   * `github_accounts`).
   */
  | { github_accounts: Record<string, never> }
  /** The logins the `gh` program of that computer has (never a token), answered `{ github_logins }`. */
  | { github_logins: Record<string, never> }
  /**
   * Add (or change) a GitHub account, answered `{ github_account }`. `kind:
   * "gh"`: one of gh's logins (`login`), checked against gh's list. `kind:
   * "token"`: its token must be in the key store of the engine's computer
   * under `id` already: a window adds one with the program's own command
   * `add_github_token_account`, never through a request; GitHub is asked
   * whose it is, and one it refuses is "GitHub did not accept this token."
   */
  | {
      github_account_add: {
        id: string;
        label: string;
        host?: string;
        login?: string;
        kind: GithubAccountKind;
      };
    }
  /** Remove a GitHub account (its token too); projects that named it name none. Answered `"ok"`. */
  | { github_account_remove: { id: string } }
  /**
   * A project's servers, answered `{ servers }` (never a private key); from
   * then on this connection is told `{ servers: { project, servers } }` of
   * every change (capability `project_servers`).
   */
  | { servers: { project: string } }
  /**
   * Keep a server for a project, answered `{ server }`. A window sends only
   * `make: true` this way (the engine makes an unlocked key, which only a
   * Windows key store allows: elsewhere "On this computer a server's key must
   * have a passphrase: …"). A locked or the person's own key is added with the
   * program's command `server_add` (it makes or reads the key, locks it, writes
   * it into the key store and sends `make: false` itself), never through a
   * request.
   */
  | {
      server_add: {
        project: string;
        name: string;
        host: string;
        /** 22 when left out. */
        port?: number;
        user: string;
        note?: string;
        rule?: ServerRule;
        make: boolean;
        locked?: boolean;
        /** `make: false` only: where the key store holds the key. */
        id?: string;
        /** `make: false` only: the key's public half. */
        key?: ServerKeyInfo;
      };
    }
  /**
   * Change a server, answered `{ server }`. A new host, port or user forgets
   * the identity it was pinned to.
   */
  | {
      server_set: {
        id: string;
        name?: string;
        host?: string;
        port?: number;
        user?: string;
        note?: string;
        rule?: ServerRule;
      };
    }
  /** Remove a server and its key, answered `"ok"`. */
  | { server_remove: { id: string } }
  /** Close a locked key the engine holds open, answered `{ server }`. */
  | { server_lock: { id: string } }
  /**
   * Open a locked key, answered `{ server }`: this computer's engine only, and
   * a window sends it with the program's command `server_unlock`, not as a
   * request. "That passphrase does not open this key."; after five wrong ones
   * in a row "Five wrong passphrases in a row: try again in a minute."
   */
  | { server_unlock: { id: string; passphrase: string } }
  /** Forget the identity a server was pinned to: its next use shows its fingerprint and asks again. Answered `{ server }`. */
  | { server_forget_host: { id: string } }
  /**
   * This computer's secrets (capability `secrets`), answered `{ secrets }`;
   * from then on this connection is told `{ secrets }` of every change.
   */
  | { secrets: Record<string, never> }
  /**
   * Keep a new secret, answered `{ secrets }`: this computer's engine only,
   * and a window sends it with the program's command `secret_add`, not as a
   * request (a value is never in a request the page sends). `rule`: `"ask"`
   * when left out.
   */
  | { secret_add: { name: string; note?: string; rule?: ServerRule; value: string } }
  /** Replace a secret's value, answered `{ secrets }`: as `secret_add`, by the program's command `secret_set`. */
  | { secret_set: { name: string; value: string } }
  /**
   * Change a secret's note or how it is asked (only what is given), answered
   * `{ secrets }`. From `ask` to `thread` it is refused while the secrets have
   * a passphrase: that goes by `secret_ask_once`.
   */
  | { secret_change: { name: string; note?: string; rule?: ServerRule } }
  /**
   * Let a secret ask only once per thread where the secrets have a
   * passphrase, answered `{ secrets }`: the passphrase checked against the
   * lock (a wrong one counts toward the five-wrong wait), the lock's state
   * left as it was. At the computer itself only: by the program's command
   * `secret_ask_once`, not as a request.
   */
  | { secret_ask_once: { name: string; passphrase: string } }
  /** Remove a secret and its value, answered `{ secrets }`. */
  | { secret_remove: { name: string } }
  /** Open the secrets' lock, answered `{ secrets }`: by the program's command `secret_unlock`, not as a request. */
  | { secret_unlock: { passphrase: string } }
  /** Close the secrets' lock now, answered `{ secrets }`. */
  | { secret_lock: Record<string, never> }
  /**
   * The secrets' passphrase, answered `{ secrets }`: `new` alone sets one,
   * `old` and `new` change it, `old` alone removes it. By the program's
   * command `secret_passphrase`, not as a request.
   */
  | { secret_passphrase: { old?: string; new?: string } }
  /**
   * The repositories the account can reach on GitHub, newest pushed first,
   * answered `{ github_repositories }`: one page of 100; with `search`, those
   * whose name holds it, over at most 3 pages. Never kept.
   */
  | { github_repositories: { account: string; search?: string | null } }
  /**
   * Say which repository on GitHub a project is (`repository`, `owner/name`
   * on `host`, github.com when left out) and which account acts on it
   * (`account`, its id; null: none). A folder with no remote gets `origin`;
   * one with remotes must point at it already. `repository` null: the one its
   * remotes name. Answered with the new list `{ projects }`.
   */
  | {
      project_repository_set: {
        dir: string;
        repository?: string | null;
        host?: string | null;
        account?: string | null;
      };
    }
  /**
   * Make a repository `name` on GitHub as `account` (private unless
   * `private: false`) for a folder with no remote, and add it as `origin`;
   * nothing is pushed. Answered with the new list `{ projects }`.
   */
  | { project_repository_create: { dir: string; name: string; private?: boolean; account: string } }
  | "account_list"
  | { account_remove: { account: string } }
  | { account_rename: { account: string; label: string } }
  | { account_pause: { account: string; paused: boolean } }
  | { catalog: { refresh: boolean } }
  | "defaults"
  | { set_profile: { thread: string; profile: string } }
  | "profile_list"
  | { profile_put: { profile: Profile } }
  | { profile_remove: { alias: string } }
  | "settings"
  | { set_settings: { settings: Settings } }
  | { agents: { project_dir: string | null } }
  /** One agent, skill or command as its file has it (capability `library_edit`); answered with `library_item`. */
  | { library_read: { kind: LibraryKind; name: string; project: string | null } }
  /**
   * Write the person's own file of one (capability `library_edit`): one of
   * Octet's own is saved as the person's of the same name. `was`: the name
   * before, when it was renamed. Answered with `library_item`.
   */
  | {
      library_save: {
        kind: LibraryKind;
        name: string;
        was?: string;
        /** Written as a new one ("New …"): refused when one of the kind already has the name. Left out otherwise. */
        new?: true;
        description: string;
        body: string;
        agent?: LibraryAgent;
      };
    }
  /**
   * The person's own goes; one of Octet's own is recorded as removed (capability
   * `library_edit`). `project`: the project on screen, so that the engine
   * refuses a project's own item of that name itself ("This one belongs to the
   * project: …"); left out when there is none.
   */
  | { library_delete: { kind: LibraryKind; name: string; project?: string } }
  /** One of Octet's own back as it came (`name`), or every removed one of the kind (no name) (capability `library_edit`). */
  | { library_restore: { kind: LibraryKind; name?: string } }
  /**
   * Ask the AI programs for accounts' limits now, without a thread (capability
   * `usage_check`): one account, or every one that can be asked. Answered with
   * `accounts`; one that could not be asked, or did not answer, is as it was.
   */
  | { usage_check: { account?: string } }
  | { set_isolation: { thread: string; isolation: Isolation } }
  /** `from`/`to`: steps by the `seq` of their message (capability `step_changes`); both left out: the whole thread. */
  | { diff: { thread: string; from?: number | null; to?: number | null } }
  | { commit: { thread: string; message: string } }
  | { push: { thread: string } }
  /** An empty title means the thread's title. */
  | { pull_request: { thread: string; title: string } }
  | { merge: { thread: string } }
  /** A suggestion from what the thread changed, written by a small model of its account (capability `written_texts`); answered with `proposed`. */
  | { propose: { thread: string; what: Proposal } }
  /** The messages a thread can go back to, newest first. */
  | { rewind_points: { thread: string } }
  /** Go back to just before the message stored at `seq`; the outcome arrives as events. */
  | { rewind: { thread: string; seq: number; files: boolean } }
  /** A new thread with everything before the message `seq`, or everything so far. */
  | { fork: { thread: string; seq?: number | null } }
  | {
      thread_side_create: {
        thread: string;
        target?: Target | null;
        account?: string | null;
        profile?: string | null;
      };
    }
  /** Save or clear a thread's unsent draft (`draft_sync`). Newest `updated_at` wins. */
  | { thread_draft_set: { thread: string; text: string; updated_at: string } }
  /** The skills a thread working in a project folder can use. */
  | { skills: { project_dir?: string | null } }
  /** Everything that can be typed as `/name` in front of a message. */
  | { commands: { project_dir?: string | null } }
  /** The working rules every AI is given (answers with `text`). */
  | "house_rules"
  /** `null` or empty: back to the built-in rules. */
  | { set_house_rules: { text?: string | null } }
  /** What Octet remembers for a project (answers with `text`). */
  | { memory: { project_dir: string } }
  | { set_memory: { project_dir: string; text: string } }
  /** Add one line to what Octet remembers for a project. */
  | { remember: { project_dir: string; text: string } }
  /** Carry on with the recent part of the conversation only. Refused while the thread is working. */
  | { compact: { thread: string } }
  /** A new conversation in the same thread: the AI is told nothing of what was said (capability `clear`). Refused while the thread is working. */
  | { clear: { thread: string } }
  /** Look for words in thread titles and messages. Every word must be in the same message (or the title). */
  | { search: { query: string; include_archived?: boolean } }
  /** Keep a thread at the top of the list, or let it go again. Refused for a sub-agent's thread. */
  | { pin: { thread: string; pinned: boolean } }
  | { thread_mute: { thread: string; muted: boolean } }
  | { desktop_active: Record<string, never> }
  /** The conversation as a Markdown document (answers with `text`). */
  | { export: { thread: string } }
  /** What was used in the last `days` days (30 when left out). */
  | { usage_history: { days?: number } }
  /** The chats of Claude Code and Codex on this computer that can be brought in. */
  | { importable: { source?: string | null } }
  /** Copy one of those chats into a new thread (answers with `thread`). */
  | { import: { source: string; id: string } }
  /** The tool servers a thread in a project folder is offered; without a folder, the user's own. */
  | { mcp_servers: { project_dir?: string | null } }
  /** Start a tool server once and ask what it offers (answers with `done`, or rejects saying why not). */
  | { mcp_test: { name: string; project_dir?: string | null } }
  /** The work Octet starts by itself (answers with `automations`). */
  | "automations"
  /** Create (an empty `id`) or replace an automation. Rejects with a sentence when something is wrong with it. */
  | { automation_put: { automation: Automation } }
  | { automation_remove: { id: string } }
  /** Run it now, switched on or not, without changing its schedule (answers with `thread`). */
  | { automation_run: { id: string } }
  /** Say a thread was looked at, or (`unread: true`) was not. */
  | { mark_read: { thread: string; unread?: boolean } }
  /** Open a terminal in a thread's folder (answers with `terminal`). */
  | { terminal_open: { thread: string; cols?: number; rows?: number } }
  /** The open terminals, of one thread or of all (answers with `terminals`). */
  | { terminals: { thread?: string | null } }
  /** Follow what a terminal prints (answers with `terminal_attached`). */
  | { terminal_attach: { id: string } }
  | { terminal_detach: { id: string } }
  /** What was typed, as the keyboard sends it. */
  | { terminal_input: { id: string; text: string } }
  | { terminal_resize: { id: string; cols: number; rows: number } }
  | { terminal_close: { id: string } }
  /**
   * Run the provider's own sign-in (`octet account add <provider> --terminal`)
   * in a terminal of this window alone: never listed, never kept, ended when
   * the window goes. Answers like `terminal_open`; the terminal requests
   * above follow it, and `terminal_ended` says how it ended. At the computer
   * only, for subscriptions only, one per window. Needs the capability
   * `sign_in_terminal`.
   */
  | { sign_in_terminal: { provider: string; cols?: number; rows?: number } }
  /**
   * The branch each thread works on and its pull request, as the engine knows
   * them now (answers with `pull_requests`, at once; `thread_git` tells what is
   * found later). `fresh`: look again for an answer older than half a minute.
   * Needs the capability `pull_requests`; a device that may only look may ask.
   */
  | { pull_requests: { threads: string[]; fresh?: boolean } }
  /**
   * Inspect checks and review comments for a thread's pull request (answers
   * with `pull_request_details`). Needs the capability `pr_extras`; a device
   * that may only look may ask.
   */
  | { pull_request_details: { thread: string } }
  /**
   * Re-run failed GitHub Actions workflow runs for a thread's pull request
   * (answers with `pull_request_rerun`). Needs the capability `pr_extras`.
   */
  | { pull_request_rerun_failed: { thread: string; run_ids: string[] } }
  /**
   * Fetch bounded failing CI check log output for a GitHub Actions workflow run
   * (answers with `pr_check_log`). Needs the capability `pr_check_logs`.
   */
  | { pr_check_log: { thread: string; run_id: number } }
  /**
   * The subscriptions' programs on that computer: their versions, the newest
   * ones and how each is updated, as the engine knows them now (answers with
   * `provider_versions`, at once; `provider_version` tells what changes).
   * `fresh`: look again for a newest version older than five minutes. Needs
   * the capability `provider_updates`; a device that may only look may ask.
   */
  | { provider_versions: { fresh?: boolean } }
  /**
   * Update a program with the command its `provider_versions` entry shows.
   * Answers `ok` once it runs; `provider_update` tells its lines and its end
   * to this window. At the computer only. Needs `provider_updates`.
   */
  | { provider_update: { provider: string } }
  /**
   * Install a program that is not installed, with the way its
   * `provider_versions` entry shows (capability `provider_install`). Answered
   * and reported as `provider_update` is (its lines and its end come as
   * `provider_update`). May be asked from another device that may act there.
   */
  | { provider_install: { provider: string } }
  /** Stop an install that runs: the installer and what it started are ended; its end says so. */
  | { provider_install_cancel: { provider: string } }
  /**
   * Start signing in to a subscription with the provider's own program,
   * without a terminal. Answers with `sign_in`; `sign_in_done` follows.
   * `device`: the person is not at the machine the engine runs on.
   */
  | {
      sign_in_start: {
        provider: string;
        label?: string | null;
        device?: boolean;
        /**
         * The id the account gets here: that of the same subscription on
         * another of the user's machines (`AccountElsewhere.account`), so
         * that Model Profiles naming it work here too. Signed in as somebody
         * else, it is added under a fresh id and `sign_in_done.note` says so.
         */
        account?: string | null;
        /**
         * The account of that computer to sign in again in its own folder
         * (capability `sign_in_again`); nothing is added, and `account` is
         * left out then.
         */
        again?: string;
        /**
         * This window follows a sign-in that needs no code and may turn into
         * one that does (`sign_in_changed`, `SignInStep.why_code`). At the
         * computer Antigravity then signs in in the browser it opens itself.
         * Left out: the code way, as before.
         */
        code_free?: boolean;
      };
    }
  /** The code the provider's page showed, for a sign-in that wants one. */
  | { sign_in_code: { id: string; code: string } }
  | { sign_in_cancel: { id: string } }
  /**
   * The folders inside a folder of the computer the engine runs on, for
   * choosing where a thread works there. `path` left out: its projects
   * folder when it has one, else the home folder. Answers with `folders`.
   */
  | { folders: { path?: string | null } }
  /**
   * The subscriptions the user has on their other machines and not on this
   * one (answers with `accounts_elsewhere`; the notification of that name
   * says when it changes). Needs the capability `accounts_elsewhere`.
   */
  | { accounts_elsewhere: Record<string, never> }
  /** For the link to Connect only (capability `shared`): what this machine has of the shared set (answers with `shared_list`). */
  | { shared_list: Record<string, never> }
  /** For the link only: items of the shared set with their content (answers with `shared`). */
  | { shared_get: { keys: SharedKey[] } }
  /** For the link only: take items of the shared set in (answers with `shared_applied`). */
  | { shared_apply: { items: SharedItem[] } }
  /**
   * Fetch a project onto the computer with `git clone` (capability
   * `projects`). Answers at once with `project_clone`; git's progress comes
   * as `project_clone_said`, the end as `project_clone_done`. `into` left
   * out: `<projects folder>/<name from the address>` (`Settings.projects_dir`).
   */
  | {
      project_clone: {
        address: string;
        branch?: string | null;
        into?: string | null;
        /** As this GitHub account (its id): `address` may be `owner/name`, and the project is recorded with it. */
        account?: string | null;
      };
    }
  /** Give a clone up: it ends with `project_clone_done`, the half-made folder removed. */
  | { project_clone_cancel: { id: string } }
  /** Where the project in a folder of that computer came from, for putting it on another machine (answers with `project_origin`). */
  | { project_origin: { cwd: string } }
  /**
   * One piece of a project copied onto this computer from another (capability
   * `project_send`). Pieces come in order from 0, at most `ATTACHMENT_PUT_PIECE`
   * characters of base64 each; piece 0 carries `about` (and optional `into`).
   * With the last piece, unpacking begins and is followed/stopped like a clone.
   */
  | {
      project_take: {
        id: string;
        index: number;
        last: boolean;
        data: string;
        about?: ProjectSent | null;
        into?: string | null;
      };
    }
  /** Pack the project in a folder of this computer into one file to copy elsewhere (answers with `project_pack`; progress/end come as notices). */
  | { project_pack: { cwd: string } }
  /** Give a pack up or away: stop packing if under way and delete the file. */
  | { project_pack_drop: { id: string } }
  /**
   * One piece of a file put on the computer to attach it there (capability
   * `attachments`). The app's program does this for the page (`attachTo`).
   * Pieces go in order from 0, at most `ATTACHMENT_PUT_PIECE` characters
   * of base64 each; the answer to the last says where the file is.
   */
  | { attachment_put: { id: string; name: string; index: number; last: boolean; data: string } }
  /** A piece of a file the stored history of `thread` names (answers with `attachment_piece`). The app's program does this for the page (`readImage`). */
  | { attachment_get: { thread: string; path: string; offset?: number } }
  /**
   * Continue a conversation that was read elsewhere (a thread of a machine
   * that is off) as a new thread on this computer (capability `adopt`).
   * At most `ADOPT_MESSAGES` messages, `ADOPT_TEXT` bytes of text. Answers
   * with `thread`.
   */
  | {
      thread_adopt: {
        project_dir: string;
        title?: string | null;
        /** Where it comes from: the other machine's name. */
        from: string;
        messages: AdoptedMessage[];
      };
    }
  /**
   * The subscriptions and API services this engine's Octet knows (capability
   * `services`), in the shape `AppInfo` carries them. Answers with `services`.
   */
  | { services: Record<string, never> }
  /**
   * Dictation for a phone (capability `dictation`): one piece of a recording,
   * handed to the machine that writes it down. `id`: made up by the window
   * (1 to 64 letters, digits, `-` and `_`); pieces in order from 0, each at
   * most `ATTACHMENT_PUT_PIECE` characters of base64 (signed 16-bit samples,
   * low byte first, 16 kHz, one channel). Held in that machine's memory only.
   * Answers `ok`.
   */
  | { dictation_put: { id: string; index: number; data: string } }
  /** Write the recording put there down, with its speech model or a service and one of its API-key accounts. Answers with `text`. */
  | {
      dictation_write: {
        id: string;
        place: DictationPlace;
        language: string | null;
        words: string[];
      };
    }
  /** Give the recording up: `dictation_write` answers `Stopped.`. Answers `ok`. */
  | { dictation_stop: { id: string } }
  /** Clean up grammar, punctuation and technical terms in dictated text with a small model (capability `voice_cleanup`, `Repeat::Unwritten`). Answers with `text`. */
  | { dictation_cleanup: { text: string; thread?: string; words?: string[] } }
  /** The speech models Octet knows, and which are on that machine. Answers with `speech_models`. */
  | { speech_models: Record<string, never> }
  /** OpenRouter's public list of speech models, asked by that machine. Answers with `cloud_speech_models`. */
  | { cloud_speech_models: Record<string, never> }
  // A thread's browser (capability `browser`). Opening, input, going somewhere and a
  // dialog's answer are never sent twice by the page (`Repeat::Unwritten` in the engine).
  /**
   * Open a page in a new tab: an `address` (`http:`, `https:`, `about:blank`) or a `port`
   * of that computer. Answers with `browser_tab` (with `load`). Refused with "Take over
   * first." while the AI has the browser, except for the thread's first tab, which gives
   * the browser to the person.
   */
  | { browser_open: { thread: string; address?: string; port?: number } }
  /** The thread's tabs, the AI's tab and the state of its browser. Answers with `browser_tabs`. */
  | { browser_tabs: { thread: string } }
  /** Follow a tab as pictures of at most `width` × `height` pixels. Answers with `browser_tab`; pictures come as `browser_frame`. */
  | { browser_attach: { thread: string; tab: string; width: number; height: number } }
  | { browser_detach: { thread: string; tab: string } }
  /** The picture `seq` of a tab was taken in: the next may come. */
  | { browser_ack: { thread: string; tab: string; seq: number } }
  /** Mouse, wheel, keys or text for a tab, from the person who has the browser (page pixels). */
  | { browser_input: { thread: string; tab: string; input: BrowserInput } }
  /** Take the browser over (`take`), or hand it back to the AI. */
  | { browser_control: { thread: string; take: boolean } }
  | { browser_go: { thread: string; tab: string; go: BrowserGo } }
  | { browser_close: { thread: string; tab: string } }
  /** The size of the thread's pages, light or dark, laid out as on a phone (what is left out stays). */
  | { browser_set: { thread: string; width?: number; height?: number; dark?: boolean; mobile?: boolean; zoom?: number } }
  /**
   * Find `text` on the tab's page (capability `browser_more`): `fresh` (a new
   * text) from the top, else the next (`forward`, left out: true) or previous
   * match after the one marked. Answers with `browser_found`.
   */
  | { browser_find: { thread: string; tab: string; text: string; forward?: boolean; fresh?: boolean } }
  /** Clear what finding marked on the tab's page. Answers `ok`. */
  | { browser_find_stop: { thread: string; tab: string } }
  /** A picture of the tab's page as shown, for the person (allowed whoever has the browser). Answers with `browser_shot`. */
  | { browser_shot: { thread: string; tab: string } }
  /** Answer the question a tab's page asks: OK (`accept`) or Cancel, with the text for a prompt. */
  | { browser_dialog: { thread: string; tab: string; accept: boolean; text?: string } }
  /** The servers the thread's own programs run on that computer (capability `browser_servers`). Answers with `browser_servers`. */
  | { browser_servers: { thread: string } }
  /** *Keep me signed in here* on or off for the thread (capability `browser_kept`); its open tabs reopen. Answers `ok`. */
  | { browser_keep: { thread: string; keep: boolean } }
  /** Forget the sign-ins kept for the thread's project: its browser closes and they are deleted. Answers `ok`. */
  | { browser_forget: { thread: string } }
  // Which browser a computer's threads use, and Google's browser downloaded into Octet's own folder (capability `browser_download`).
  /** Which browser that computer uses, and what Octet can download for it. Answers with `browser_status`. */
  | { browser_status: Record<string, never> }
  /** Start downloading the browser Octet offers (one at a time; asking again is the same download). Answers with `browser_status`; how it goes comes as `browser_install`. */
  | { browser_install: Record<string, never> }
  /** Stop the download under way; nothing of it stays. Answers `ok`. */
  | { browser_install_cancel: Record<string, never> }
  /** Delete the browser Octet downloaded (never an installed one, never sign-ins). Answers with `browser_status`. */
  | { browser_remove: Record<string, never> }
  /** Check whether a newer signed Octet release is out for that computer (capability `self_update`). Answers with `octet_update`. */
  | { octet_update_check: { now?: boolean } }
  /** Download, verify, install side-by-side and hand over to the newest signed Octet release on that computer (capability `self_update`). Answers with `octet_update`. */
  | { octet_update: Record<string, never> }
  // Desktop Computer Use (capability `computer_use`).
  /** Whether Computer Use is enabled and ready on this computer (`computer_status`). */
  | { computer_status: Record<string, never> }
  /** Desktop windows visible on this computer (`computer_windows`). */
  | { computer_windows: { thread?: string | null; include_virtual?: boolean } }
  /** Current Computer Use state for `thread` (`computer_state`). */
  | { computer_state: { thread: string } }
  /** Start receiving live preview frames for `thread`'s Computer Use session (`computer_frame`). */
  | { computer_follow: { thread: string; window?: string | null; width: number; height: number } }
  /** Stop receiving live preview frames for `thread`'s Computer Use session. */
  | { computer_unfollow: { thread: string } }
  /** Acknowledge receipt of a Computer Use preview frame (`seq`) so the next frame may be sent. */
  | { computer_frame_ack: { thread: string; seq: number } }
  /** Control a thread's Computer Use session (take over, hand back, pause, emergency stop, or revoke approved apps). */
  | { computer_control: { thread: string; control: ComputerControlAction } }
  /** Send direct pointer or keyboard input to a window while taking over a Computer Use session. Never logged. */
  | { computer_input: { thread: string; window: string; input: ComputerInput } }
  /** Start, stop, or inspect a sandboxed desktop backend on this computer. */
  | { computer_sandbox: { sandbox: ComputerSandboxAction } }
  /** One of the AI's Computer Use tools, asked by Octet's local tool server while the thread's turn runs. */
  | { computer_tool: { thread: string; name: string; input?: unknown } };

// ───────────────────────── desktop computer use (`proto.rs`: ComputerStatus, ComputerState, …) ─────────────────────────

/** How Computer Use isolates desktop windows on this computer (`Settings::computer_use_mode`). */
export type ComputerMode = "scoped" | "virtual_desktop" | "sandbox";

/** Who currently holds control of a thread's Computer Use session. */
export type ComputerHolder = "idle" | "ai" | "user" | "paused";

/** Bounding rectangle of a desktop window in screen coordinates. */
export interface ComputerRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** Metadata for a single desktop window visible to Computer Use. */
export interface ComputerWindow {
  id: string;
  app: string;
  exe: string;
  title: string;
  pid: number;
  bounds: ComputerRect;
  focused: boolean;
  minimized: boolean;
  virtual_desktop: boolean;
  approved: boolean;
  sentinel?: string | null;
}

/** Readiness and active status of Computer Use on this computer. */
export interface ComputerStatus {
  enabled: boolean;
  remote_allowed: boolean;
  mode: ComputerMode;
  os: string;
  accessibility_ready: boolean;
  screen_capture_ready: boolean;
  input_ready: boolean;
  virtual_desktop_ready: boolean;
  sandbox_backends: string[];
  missing_tools: string[];
  permissions_hint?: string | null;
  active_thread?: string | null;
  active_app?: string | null;
  sandbox_active: boolean;
  sandbox_backend?: string | null;
  sandbox_display?: string | null;
  sandbox_note: string;
}

/** Live Computer Use state for one thread. */
export interface ComputerState {
  enabled: boolean;
  mode: ComputerMode;
  holder: ComputerHolder;
  active_window?: ComputerWindow | null;
  approved_apps: string[];
  lock_owner?: string | null;
  lock_owner_title?: string | null;
  last_action?: string | null;
  paused_reason?: string | null;
  sandbox_active: boolean;
  sandbox_backend?: string | null;
  sandbox_display?: string | null;
  note?: string | null;
}

/** High-visibility alert payload emitted while Computer Use is actively controlling a window (or has stopped). */
export interface ComputerAlert {
  active: boolean;
  thread?: string | null;
  app?: string | null;
  message?: string | null;
}

/** User control action for a thread's Computer Use session (`computer_control`). */
export type ComputerControlAction =
  | { action: "take_over" }
  | { action: "hand_back" }
  | { action: "pause" }
  | { action: "emergency_stop" }
  | { action: "revoke_app"; app: string }
  | { action: "revoke_all" };

/** Direct pointer or keyboard input forwarded to a window during takeover (`computer_input`). */
export type ComputerInput =
  | { kind: "click"; x: number; y: number; button?: string; count?: number }
  | { kind: "move"; x: number; y: number }
  | { kind: "scroll"; x: number; y: number; dx: number; dy: number }
  | { kind: "type"; text: string }
  | { kind: "key"; key: string; modifiers?: string[] };

/** Lifecycle action for an optional sandboxed desktop backend (`computer_sandbox`). */
export type ComputerSandboxAction =
  | {
      action: "start";
      backend: string;
      project_dir?: string | null;
      network?: boolean;
      read_only_project?: boolean;
    }
  | { action: "stop" }
  | { action: "status" };

// ───────────────────────── a thread's browser (`proto.rs`: BrowserTab, BrowserState, …) ─────────────────────────

/** A server a thread's own programs run on that computer (`proto.rs`: LocalServer). */
export interface LocalServer {
  port: number;
  /** The program's name (`node`), empty when it could not be read. */
  program?: string;
  /** When that program started. */
  since?: string | null;
}

export interface BrowserModifiers {
  alt: boolean;
  ctrl: boolean;
  meta: boolean;
  shift: boolean;
}

export type BrowserButton = "none" | "left" | "middle" | "right";

/** Something a person does in a tab. Positions are in the page's own pixels. */
export type BrowserInput =
  | {
      mouse: {
        action: "move" | "press" | "release";
        x: number;
        y: number;
        button?: BrowserButton;
        /** How many clicks this press or release is part of (2 for the second of a double click). */
        clicks?: number;
        modifiers?: BrowserModifiers;
      };
    }
  /** The wheel turned at a place: by `dx`, `dy` pixels (positive `dy` is down). */
  | { wheel: { x: number; y: number; dx: number; dy: number; modifiers?: BrowserModifiers } }
  /** A key went down or up, by its name as a browser gives it (`a`, `Enter`, `ArrowLeft`). */
  | { key: { key: string; down: boolean; modifiers?: BrowserModifiers } }
  /** Whole text, put in where the focus is (a phone's keyboard, a composed word). */
  | { text: { text: string } };

export type BrowserGo =
  | { address: { address: string } }
  | { back: Record<string, never> }
  | { forward: Record<string, never> }
  | { reload: Record<string, never> }
  /** Capability `browser_more`: load again without the browser's stored copies. Answers `ok` once loaded. */
  | { hard_reload: Record<string, never> }
  /** Capability `browser_more`: stop the page loading. Answers with `browser_tab` (no `load`). */
  | { stop: Record<string, never> };

export interface BrowserTab {
  /** `t1`, `t2`, … in the order the tabs were opened. */
  id: string;
  url: string;
  title: string;
  /** The tab whose page opened this one. */
  opener?: string | null;
  crashed?: boolean;
  /** Its page is loading (capability `browser_more`; left out when not): Refresh is Stop then. */
  loading?: boolean;
}

/** A question a page asks (alert, confirm, prompt); nothing else can be done on it until it is answered. */
export interface BrowserDialog {
  tab: string;
  kind: "alert" | "confirm" | "prompt" | string;
  text: string;
  default_text?: string;
}

/** The state of a thread's browser, as every window is told it. */
export interface BrowserState {
  thread: string;
  control?: "ai" | "person";
  dialogs?: BrowserDialog[];
  width: number;
  height: number;
  dark?: boolean;
  mobile?: boolean;
  /** The last sentence worth showing (why the tabs went away, that the person has the browser now). */
  said?: string | null;
  /** *Keep me signed in here* is on: its pages open where its project's sign-ins last. */
  kept?: boolean;
  /** Sign-ins are kept for its project on that computer (*Forget these sign-ins* deletes them). */
  kept_any?: boolean;
  /** The pages' zoom in percent (capability `browser_more`; left out: 100). */
  zoom?: number;
}

/** How a page opened loaded; `stopped`: the person stopped it (never an error). */
export type BrowserLoad = "loaded" | "timed_out" | "stopped" | { failed: { text: string } };

/** A browser that is on a computer (`proto.rs`: BrowserFound). */
export interface BrowserFound {
  /** `edge`, `chrome`, `chromium`, `downloaded`, or `named` (a test's). */
  kind: string;
  /** Its name for a person ("Microsoft Edge"). */
  name: string;
  path: string;
  version?: string | null;
}

/** The browser Octet can download for a computer. */
export interface BrowserOffer {
  version: string;
  /** The size of the download, in bytes. */
  bytes: number;
  /** What it takes once unpacked, in bytes. */
  unpacked: number;
  /** Where it comes from (its address). */
  from: string;
  /** It is newer than Octet's own downloaded browser that is there. */
  newer?: boolean;
}

/** Something a computer lacks for the downloaded browser (Linux). */
export interface BrowserLack {
  /** `libraries` or `sandbox`. */
  kind: string;
  text: string;
  /** The command to run in a terminal (it may be several lines). */
  run?: string | null;
}

export type BrowserInstallStep = "fetching" | "checking" | "unpacking" | "done" | "failed" | "cancelled";

/** How the download of a browser goes (`browser_install`, told to every window). */
export interface BrowserInstall {
  step: BrowserInstallStep;
  /** How far the step is, of `total` (bytes). */
  have?: number;
  total?: number;
  version?: string;
  /** Why it failed, in a sentence; nothing was installed. */
  error?: string | null;
}

/** Which browser a computer's threads use (`browser_status`). */
export interface BrowserStatus {
  /** The browser the threads use now; none: no browser was found. */
  using?: BrowserFound | null;
  /** Octet's own downloaded browser, when there is one. */
  downloaded?: BrowserFound | null;
  /** What Octet can download there; none when it has nothing for that kind of computer, or the browser cannot run there. */
  offer?: BrowserOffer | null;
  /** Why no browser can run there at all (Octet runs as root), one sentence. */
  cannot?: string | null;
  lacks?: BrowserLack[];
  /** The download under way, or the last one's end while the engine runs. */
  installing?: BrowserInstall | null;
  /** Sentences worth knowing (what the downloaded browser is and is not). */
  notes?: string[];
  /** That computer's name, for "into Octet's own folder on …". */
  machine?: string;
  /** `windows`, `linux` or `macos`. */
  system?: string;
}

/** Where a machine turns a recording into text (`dictation_write`). */
export type DictationPlace =
  | { computer: { model: string | null } }
  | { service: { provider: "openai" | "xai" | "openrouter"; account: string; model: string | null } };

/** What a window can ask an engine for, by the names in its `Welcome` (`octet-core`: `CAPABILITIES`), and `mirror`: the line reads Connect's copy, which only reads. */
export type Capability =
  | "terminals"
  | "request_ids"
  | "sign_in"
  | "stay_on"
  | "voice"
  | "folders"
  | "connect"
  | "shared"
  | "shared_secrets"
  | "accounts_elsewhere"
  | "projects"
  | "github_accounts"
  | "project_merge"
  | "attachments"
  | "adopt"
  | "services"
  | "dictation"
  | "browser"
  | "browser_servers"
  | "browser_kept"
  | "browser_download"
  /** A project's servers and the AI's server tools (`servers`, `server_*`). */
  | "project_servers"
  /** Hard reload, stop, zoom, find on page and a picture of the page. */
  | "browser_more"
  /** This computer's secrets the AI uses by name (`secrets`, `secret_*`). */
  | "secrets"
  /** The AI's questions with choices (`question_request`, `question_resolved`, `answer`). */
  | "questions"
  /** Copying a project folder here from another computer in pieces (`project_take`). */
  | "project_send"
  /** Removing a project with its folder and files (`project_remove`'s `files`, `files_removable`, `project_files_kept`). */
  | "project_files"
  /** Checking for and installing Octet's own updates on that computer (`octet_update_check`, `octet_update`). */
  | "self_update"
  | "guard"
  | "carry_on"
  | "written_texts"
  | "step_changes"
  | "queue_held"
  | "queue_edit"
  | "clear"
  | "synced_app_settings"
  | "hard_queue"
  | "computer_use"
  | "mirror";

/** The `info` line written right after every `cleared` event (`octet-core`: `event::CLEARED_TEXT`). */
export const CLEARED_TEXT = "New conversation from here: the AI starts again and is not told what was said above.";

/** The `info` line written right after every `compacted` event (`octet-core`: `event::COMPACTED_TEXT`). */
export const COMPACTED_TEXT =
  "The conversation was compacted: the AI carries on from a summary of what came before.";

/** The most text one piece of `attachment_put` may carry (base64). */
export const ATTACHMENT_PUT_PIECE = 256 * 1024;
/** The most bytes of a file one `attachment_piece` carries. */
export const ATTACHMENT_GET_PIECE = 192 * 1024;
/** The largest file that can be put on, or fetched from, another computer (25 MiB). */
export const ATTACHMENT_MOST = 25 * 1024 * 1024;
/** The largest packed project that can be copied to another computer (2 GiB). */
export const PROJECT_SEND_MOST = 2 * 1024 * 1024 * 1024;
/** The most messages `thread_adopt` brings in. */
export const ADOPT_MESSAGES = 5_000;
/** The most text (bytes of UTF-8) those messages may be together. */
export const ADOPT_TEXT = 8 * 1024 * 1024;

/** One message of a conversation that is continued here (`thread_adopt`). */
export interface AdoptedMessage {
  /** `user` or `assistant`. */
  role: "user" | "assistant";
  text: string;
  ts?: string | null;
}

/** What a packed project folder is (`project_take`). */
export interface ProjectSent {
  name: string;
  git: boolean;
  branch?: string | null;
  head?: string | null;
  origin?: string | null;
  upstream?: string | null;
  exclude?: string | null;
  size: number;
}

/** Where a project came from (the answer to `project_origin`). */
export interface Origin {
  /** Its remote `origin`; `null` when it has none. */
  address?: string | null;
  /** The branch that is checked out; `null` when none is. */
  branch?: string | null;
  /** There are commits that were never pushed. */
  unpushed?: boolean;
  /** There are changes that are not committed. */
  changes?: boolean;
  /** The top folder of the project's repository. */
  root?: string | null;
  /** The set-up command in `.octet/copy.json` of its last commit. */
  setup?: string | null;
}

/** An item of the shared set, by kind and name. */
export interface SharedKey {
  kind: string;
  name: string;
}

/** An item a machine has of the shared set (the answer to `shared_list`). */
export interface SharedEntry {
  kind: string;
  name: string;
  /** Equal on every machine exactly when the content is; empty with `unfit`. */
  hash: string;
  /** Why it is here but cannot be shared. */
  unfit?: string | null;
}

/** An item of the shared set with its content; without content: it is to be removed. */
export interface SharedItem {
  kind: string;
  name: string;
  content?: unknown;
  hash?: string | null;
  /** What it is expected to replace (the hash listed for it; empty: not here). */
  was?: string | null;
}

/** An item `shared_apply` could not take, and why. */
export interface SharedFailure {
  kind: string;
  name: string;
  why: string;
  /** What is here changed meanwhile; nothing was changed. */
  changed_here?: boolean;
}

/** A subscription the user has on another machine and not here (`accounts_elsewhere`). */
export interface AccountElsewhere {
  provider: string;
  /** The name it has there. */
  label: string;
  /** Who it is signed in as there; empty when that machine does not know. */
  identity: string;
  /** Its id there: `sign_in_start.account` signs it in here under this id. */
  account: string;
  /** The machines it is signed in on (device ids). */
  devices: string[];
}

/** The folders inside one folder of a computer (the answer to `folders`): no files, nothing hidden. */
export interface FolderList {
  /** The folder that was listed. */
  path: string;
  /** The folder it is in; `null` at the top. */
  parent?: string | null;
  /** Where to start from: the drives on Windows, `/` elsewhere. */
  roots?: string[];
  folders?: FolderEntry[];
}

export interface FolderEntry {
  name: string;
  /** It is a project kept with git. */
  git?: boolean;
}

/** A terminal: a shell running in a thread's folder, kept open by Octet. */
export interface TerminalInfo {
  id: string;
  thread: string;
  cwd: string;
  /** The program that reads what is typed, as a name to show. */
  shell: string;
  cols: number;
  rows: number;
  started_at: string;
}

/** One place the words of a search were found. */
export interface SearchHit {
  thread: string;
  title: string;
  project_dir: string;
  /** The message they were found in; `null` or missing: in the title. */
  seq?: number | null;
  /** About 160 characters around the first word found, on one line. */
  snippet: string;
  ts: string;
}

/** What one model on one account used. */
export interface UsageTotal {
  provider: string;
  model: string;
  account?: string | null;
  turns: number;
  input_tokens: number;
  output_tokens: number;
  /** The sum of the costs the provider reported; `null` when it reported none. */
  cost_usd?: number | null;
}

export interface UsageDay {
  /** `YYYY-MM-DD`, in this computer's time. */
  date: string;
  rows: UsageTotal[];
}

export interface UsageHistory {
  /** The days that have any usage, oldest first. */
  days: UsageDay[];
  /** The same over the whole period, largest first. */
  totals: UsageTotal[];
}

/** A chat of another program that can be brought into Octet. */
export interface ImportableChat {
  /** `claude` or `codex`. */
  source: string;
  id: string;
  title: string;
  project_dir?: string | null;
  updated_at: string;
  messages: number;
}

/** A message a thread can go back to. */
export interface RewindPoint {
  /** Where the message is stored in the thread's log. */
  seq: number;
  text: string;
  ts: string;
  /** The files were recorded before this message, so they can be put back. */
  files?: boolean;
}

export type Response =
  | "ok"
  | { thread: ThreadSnapshot }
  | { threads: ThreadSnapshot[] }
  | { subscribed: { thread: ThreadSnapshot; events: OctetEvent[] } }
  | { account: Account }
  | { accounts: Account[] }
  | { catalog: ProviderCatalog[] }
  | { defaults: Defaults }
  | { profiles: Profile[] }
  | { settings: Settings }
  | { agents: AgentInfo[] }
  | { library_item: LibraryItem }
  | { diff: DiffView }
  /** Something was done; `text` is one sentence saying what. */
  | { done: { text: string } }
  /** A suggestion (`propose`): its first line and the rest. An empty title: none this time. */
  | { proposed: { title: string; body?: string } }
  | { rewind_points: RewindPoint[] }
  | { skills: SkillInfo[] }
  | { commands: CommandInfo[] }
  /** A piece of text that was asked for (the working rules, a memory). */
  | { text: { text: string } }
  | { search_hits: SearchHit[] }
  /**
   * What deleting a thread would take (`thread_delete_look`): `files`, the
   * files in a no-project thread's own folder (0 for none, or a thread with a
   * project); `worktree_alone`, it has its own copy of the project that no
   * other thread uses.
   */
  | { thread_delete_look: { files: number; worktree_alone: boolean } }
  /** The projects (`project_list`, `project_set`, `project_remove`): pinned first, then by the name shown. */
  | { projects: ProjectInfo[] }
  /** A project's branch and its threads together (`project_work`). */
  | { project_work: ProjectWork }
  /** These files clash; the combining was left open in the copy (`thread_update` with `leave_open`). */
  | { clash: { files: string[] } }
  /** What a Merge all came to (`project_merge_all`). */
  | { merged_all: MergedAll }
  | { usage_history: UsageHistory }
  | { importable: ImportableChat[] }
  | { mcp_servers: McpServerInfo[] }
  | { automations: Automation[] }
  | { terminal: TerminalInfo }
  | { terminals: TerminalInfo[] }
  /** `output`: what the terminal printed lately, in pieces of base64. */
  | { terminal_attached: { terminal: TerminalInfo; output: string[]; seq?: number } }
  /** A sign-in has begun. */
  | { sign_in: SignInStep }
  | { folders: FolderList }
  | { shared_list: { items: SharedEntry[] } }
  | { shared: { items: SharedItem[] } }
  /** The shared items were taken in, but for these. */
  | { shared_applied: { failed: SharedFailure[] } }
  | { accounts_elsewhere: AccountElsewhere[] }
  /** A clone has begun: the id its notices carry, and the folder it goes into. */
  | { project_clone: { id: string; path: string } }
  /** How many threads moved when re-pointing a project folder (`project_relocate`). */
  | { project_relocated: { moved: number } }
  /** Current synced unsent draft for a thread (`thread_draft_set`, capability `draft_sync`). */
  | { thread_draft: { thread: string; draft?: ThreadDraft | null } }
  | { project_origin: Origin }
  /** A piece of a project was taken (`project_take`): where the project goes. */
  | { project_take: { path: string } }
  /** Packing has begun (`project_pack`): the id its notices carry. */
  | { project_pack: { id: string } }
  | { github_accounts: GithubAccount[] }
  | { github_account: GithubAccount }
  | { github_logins: GithubLogin[] }
  | { github_repositories: GithubRepo[] }
  /** A project's servers (`servers`). */
  | { servers: ServerInfo[] }
  /** One server, as it is now (`server_add`, `server_set`, `server_lock`, `server_unlock`, `server_forget_host`). */
  | { server: ServerInfo }
  /** This computer's secrets and their lock, as they are now (every `secret*` request). */
  | { secrets: SecretList }
  /** A piece was taken; with the last one, where the whole file is now on that computer. */
  | { attachment_put: { path?: string | null } }
  /** A piece of a file: `data` in base64, `size` the whole file's size in bytes. */
  | { attachment_piece: { data: string; size: number; last?: boolean } }
  | { services: Services }
  | { speech_models: SpeechModel[] }
  | { cloud_speech_models: CloudSpeechModel[] }
  /** A tab of a thread's browser: the one opened (with how its page loaded) or followed. */
  | { browser_tab: { tab: BrowserTab; load?: BrowserLoad | null } }
  /** What finding on a page found: how many matches, and which is marked (1-based; 0: none). */
  | { browser_found: { matches: number; current: number } }
  /** A picture of a tab's page (`browser_shot`): a PNG in base64. */
  | { browser_shot: { png: string } }
  /** A thread's tabs, oldest first, the AI's tab and the state of its browser. */
  | { browser_tabs: { thread: string; tabs?: BrowserTab[]; current?: string | null; state: BrowserState } }
  /** The servers a thread's own programs run, by port. */
  | { browser_servers: { thread: string; servers?: LocalServer[] } }
  /** Which browser that computer uses (`browser_status`, `browser_install`, `browser_remove`). */
  | { browser_status: BrowserStatus }
  /** What is known of the threads' branches and pull requests (`pull_requests`): one per thread asked about that exists. */
  | { pull_requests: { found?: ThreadGit[] } }
  /** Checks and review comments of a thread's pull request (`pull_request_details`). */
  | { pull_request_details: PullRequestDetails }
  /** How many failed workflow runs were asked to re-run (`pull_request_rerun_failed`). */
  | { pull_request_rerun: { count?: number } }
  /** Bounded failing CI check log output (`pr_check_log`). */
  | { pr_check_log: { log?: string; truncated?: boolean } }
  /** The subscriptions' programs on that computer (`provider_versions`). */
  | { provider_versions: { found?: ProviderVersion[] } }
  /** Octet's own update status on that computer (`octet_update_check`, `octet_update`). */
  | { octet_update: OctetUpdateStatus }
  /** Whether Computer Use is enabled and ready on this computer (`computer_status`, `computer_sandbox`). */
  | { computer_status: ComputerStatus }
  /** Desktop windows visible on this computer (`computer_windows`). */
  | { computer_windows: { windows: ComputerWindow[] } }
  /** Current Computer Use state for a thread (`computer_state`, `computer_control`, `computer_follow`). */
  | { computer_state: ComputerState }
  /** Answer from one of the AI's Computer Use tools (`computer_tool`). */
  | { computer_tool: { text: string; error?: boolean } };

/** What a computer's Octet self-updater is doing right now (`proto.rs`: OctetUpdatePhase). */
export type OctetUpdatePhase = "idle" | "checking" | "updating" | "restarting";

/** Octet's own update status on one computer (`proto.rs`: OctetUpdateStatus). */
export interface OctetUpdateStatus {
  /** The Octet version running right now. */
  current: string;
  /** Newer signed release found on GitHub, if any. */
  available?: string | null;
  /** Newer signed release already installed on disk, waiting to restart into it. */
  installed?: string | null;
  phase: OctetUpdatePhase;
  /** Plain-language reason if the last explicit check or update failed. */
  error?: string | null;
  /** When this computer last checked for updates (RFC 3339). */
  checked_at?: string | null;
}

/** How one install of a program is updated: what runs, word for word, and the kind of install. */
export interface UpdateWay {
  command: string;
  /** `native`, `npm`, `winget` or `homebrew`. */
  kind: string;
}

/** A subscription's program on a computer (`provider_versions`, `provider_version`). */
export interface ProviderVersion {
  provider: string;
  /** What its own `--version` says; null when it could not be read or is not asked. */
  installed?: string | null;
  /** The newest version its maker has out for this install; null while unknown or switched off. */
  newest?: string | null;
  /** Missing: Octet knows no documented way to update this install, and offers none. */
  update?: UpdateWay | null;
  /** Being updated now. */
  busy?: boolean;
  checked_at?: string | null;
  /** Why it cannot be updated now, in one sentence: only while a thread of it works. */
  in_use?: string | null;
  /** Its threads that are idle with the program still open: an update puts them to rest first. Missing: none. */
  idle_threads?: number;
  /**
   * Not installed, and Octet can install it with its maker's own installer
   * (capability `provider_install`: Claude Code, Codex and Antigravity). `installed` is null.
   */
  install?: ProviderInstallWay | null;
  /** Not installed, and Octet does not install it: its maker's page (capability `provider_install`). */
  page?: string | null;
}

/** How Octet would install a program that is not installed (`provider_install`); all of it is the engine's. */
export interface ProviderInstallWay {
  /** The maker's line, as the maker prints it. */
  command: string;
  /** Where the installer is fetched from. */
  from: string;
  /** Where the program lands, as a person reads it (`~/.local/bin`). */
  lands: string;
  /** What else it changes, in one sentence; missing when nothing. */
  changes?: string | null;
}

/** How an update goes (`provider_update`): lines it printed, and once its end. */
export interface ProviderUpdateProgress {
  provider: string;
  lines?: string[];
  end?: { ok?: boolean; version?: string | null; text?: string };
}

/** A pull request's state as GitHub says it; `other`: one this build does not know. */
export type PullRequestState = "open" | "draft" | "merged" | "closed" | "other";

/** A pull request as GitHub's own program (`gh`) tells it. */
export interface PullRequestInfo {
  number: number;
  /** Its page on GitHub. */
  url: string;
  title: string;
  state: PullRequestState;
}

/** One status check on a pull request (`pull_request_details`). */
export interface PrCheck {
  name: string;
  state: string;
  bucket: string;
  link?: string | null;
  workflow?: string | null;
  run_id?: string | null;
}

/** One review or general comment on a pull request (`pull_request_details`). */
export interface PrComment {
  id: string;
  author: string;
  body: string;
  path?: string | null;
  line?: number | null;
  created_at?: string | null;
  url?: string | null;
}

/** Checks and review comments of a pull request (`pull_request_details`). */
export interface PullRequestDetails {
  number: number;
  checks: PrCheck[];
  comments: PrComment[];
}

/** The branch a thread works on and that branch's pull request (`pull_requests`, `thread_git`). */
export interface ThreadGit {
  thread: string;
  /** None outside git, on a detached head, without a project folder, and before the engine has looked. */
  branch?: string | null;
  pull_request?: PullRequestInfo | null;
}

/**
 * A project of this computer (capability `project_pages`): a folder, named by
 * its full path exactly as its threads' `project_dir` names it.
 */
export interface ProjectInfo {
  dir: string;
  /** The person's name for it; left out, the folder's own name is shown. */
  name?: string | null;
  pinned: boolean;
  /** The folder is there and is a folder (one that did not answer in two seconds counts as there). */
  exists: boolean;
  /** The command run after a Merge all (capability `project_merge`); left out, none. */
  check?: string | null;
  /**
   * Its repository on GitHub (capability `github_accounts`): the one recorded
   * for it, else the one its remotes name (upstream, github, origin, then
   * any other); left out, none.
   */
  repository?: GithubRepository | null;
  /** The name of the remote that points at it. */
  remote?: string | null;
  /** That remote is reached over SSH: the person's own SSH is used, never the account's token. */
  over_ssh?: boolean;
  /** The GitHub account (its id) git and gh act on it as; left out, the person's own setup. */
  github_account?: string | null;
  /**
   * Its engine would delete the folder with the project (capability
   * `project_files`): a real folder, not a link, directly inside that
   * computer's projects folder. Left out: it would not.
   */
  files_removable?: boolean;
}

/** How a GitHub account's token is had: asked of gh each time, or kept in the key store. */
export type GithubAccountKind = "gh" | "token";

/** A GitHub account git and gh act as (never its token). */
export interface GithubAccount {
  id: string;
  label: string;
  host: string;
  login: string;
  kind: GithubAccountKind;
  /** It can be used now: gh still has the login, or the key store still has the token. */
  usable: boolean;
}

/** When the person is asked before the AI uses a server: every use, or the first in each thread. */
export type ServerRule = "ask" | "thread";

/** The public half of a server's key: the line for the server's `~/.ssh/authorized_keys`. */
export interface ServerKeyInfo {
  /** `ssh-ed25519`, `ecdsa-sha2-nistp256`, … (never RSA) */
  algorithm: string;
  /** `ssh-ed25519 AAAA… octet-staging` */
  public: string;
  /** `SHA256:…` */
  fingerprint: string;
}

/** The identity a server showed (its host key), as pinned. */
export interface ServerHostKey {
  algorithm: string;
  fingerprint: string;
  /** As `known_hosts` writes it. */
  key: string;
}

/** A project's server (capability `project_servers`). Never a private key. */
export interface ServerInfo {
  id: string;
  /** The project's folder. */
  project: string;
  name: string;
  host: string;
  port: number;
  user: string;
  note: string;
  key: ServerKeyInfo;
  /** Its key is kept locked with a passphrase. */
  locked: boolean;
  /** The identity it is pinned to; none before its first use. */
  host_key?: ServerHostKey | null;
  /** A different identity it answered with since: every use is refused until `server_forget_host`. */
  host_key_changed?: ServerHostKey | null;
  rule: ServerRule;
  /** RFC 3339. */
  last_used?: string | null;
  /** It can be used now: its key has no passphrase, or the engine holds it open. */
  unlocked: boolean;
}

/** A secret of this computer (capability `secrets`). Never its value. */
export interface SecretInfo {
  /** 1–63 of a-z, 0-9 and dashes, starting with a letter or digit. */
  name: string;
  /** What it is for: the AI sees this, never the value. */
  note: string;
  /** When the person is asked before a use: every use, or the first in each thread. */
  rule: ServerRule;
  /** When it was added or its value replaced (RFC 3339); a changed note or rule does not count. */
  changed: string;
}

/** The one lock of all the secrets: no passphrase, a passphrase and closed, or open in the engine's memory. */
export type SecretLock = "none" | "locked" | "open";

/** This computer's secrets and their lock (`secrets`, every `secret_*`, and the notice). */
export interface SecretList {
  secrets: SecretInfo[];
  lock: SecretLock;
  /** The key store is files (Linux, or `OCTET_SECRET_STORE=file`): a passphrase is required. */
  lock_required: boolean;
}

/** A login the gh program has. */
export interface GithubLogin {
  host: string;
  login: string;
  /** The one gh uses for that host when nobody says which. */
  active: boolean;
}

/** A repository on GitHub. */
export interface GithubRepository {
  host: string;
  owner: string;
  name: string;
}

/** A repository an account can reach (`github_repositories`). */
export interface GithubRepo {
  owner: string;
  name: string;
  private: boolean;
  description?: string | null;
  /** When it was last pushed to (RFC 3339). */
  pushed_at?: string | null;
  default_branch?: string | null;
}

/**
 * A project's branch and its threads together (capability `project_merge`).
 * A project whose folder is not in git, or is gone, has no `branch` and no
 * `threads`.
 */
export interface ProjectWork {
  /** The branch the project folder is on; null on no branch (detached), outside git, or gone. */
  branch: string | null;
  /** How many tracked files in the project folder have changes not committed. */
  uncommitted: number;
  /** Commits its branch has that the branch it follows on the remote has not; null: it follows none. */
  to_push: number | null;
  /**
   * Commits the branch it follows on the remote has that its branch has not,
   * after a fetch at most every 5 minutes (capability `github_accounts`);
   * left out: it follows none, or the fetch failed.
   */
  to_pull?: number | null;
  /** The remote's name (the one its branch follows, else origin, else the first); null: none. */
  remote: string | null;
  /** One per thread with a copy of its own (archived ones too, never a sub-agent), newest activity first. */
  threads: ThreadWork[];
}

/** One thread of a project, as merging it goes. */
export interface ThreadWork {
  thread: string;
  /** The branch of its copy. */
  branch: string;
  /** Commits its branch has that the project's branch has not. */
  ahead: number;
  /** Commits the project's branch has that its branch has not. */
  behind: number;
  /** Its copy has changes not committed. */
  uncommitted: boolean;
  /** The files that would clash if it were merged now: [] none; null, this computer's git cannot say (older than 2.38). */
  clashes: string[] | null;
  /** A combining is open in its copy: the files that still have both versions ([] once all are finished); null, none is open. */
  combining: string[] | null;
  /** Its AI (or one of its sub-agents) is working. */
  working: boolean;
  /** Its copy's folder was put away (the thread is archived). */
  put_away: boolean;
  /** Its branch has commits since its copy was made and the project's branch has all of them (absent from an older engine). */
  merged?: boolean;
}

/** What a Merge all came to. */
export interface MergedAll {
  /** The threads merged, in order. */
  merged: string[];
  /**
   * The threads passed over: `why` follows the thread's name ("is still working",
   * "is in the middle of combining", "has nothing to merge", "is not a thread of
   * this project with a copy of its own").
   */
  skipped: { thread: string; why: string }[];
  /** The thread it stopped at: the files that clash ([] when it failed otherwise) and why. */
  stopped: { thread: string; files: string[]; why: string } | null;
  /** The threads not got to after the stop, in order. */
  left: string[];
  /** The check command's end, when it ran: `said` is the last 4000 characters it printed. */
  check: { ok: boolean; said: string } | null;
}

export type Notification =
  | { event: { thread: string; event: OctetEvent } }
  | { thread: ThreadSnapshot }
  /** A thread was deleted (here or from another window or device): once per thread, sub-agents' too. */
  | { thread_deleted: { thread: string } }
  /**
   * The projects changed (`project_set`, `project_remove`; capability
   * `project_pages`). Sent only to a window that has asked for the projects.
   */
  | { projects: ProjectInfo[] }
  /**
   * A project's threads went but its folder could not be deleted whole
   * (`project_remove` with `files`; capability `project_files`): the project
   * is still listed. `error` is a plain sentence. The new list follows.
   */
  | { project_files_kept: { dir: string; error: string } }
  /**
   * A project's work changed (capability `project_merge`). Sent only to a
   * window that asked for that project (`project_work`), with `dir` as it named it.
   */
  | { project_work: { dir: string; work: ProjectWork } }
  | { accounts: Account[] }
  | { catalog: ProviderCatalog[] }
  | { stopping: { for_update: boolean } }
  /** Octet is being removed from the computer; the window closes next. */
  | { quitting: Record<string, never> }
  | { profiles: Profile[] }
  | { settings: Settings }
  /** The list of automations, or one of their run times, changed. */
  | { automations: Automation[] }
  /** Something a followed terminal printed, as base64; `seq` counts the pieces. */
  | { terminal_output: { id: string; data: string; seq?: number } }
  /** The terminals a thread has open now. */
  | { terminals: { thread: string; terminals: TerminalInfo[] } }
  | { alert: { id?: string; thread: string | null; kind?: AlertKind; quiet_phone?: boolean; title: string; text: string } }
  /** The provider's program said something to the person signing in, and waits on. */
  | { sign_in_said: { id: string; provider: string; text: string } }
  /**
   * What to show for a sign-in under way changed (the same `id`): one
   * without a code turned into the code way. Only to the window that asked
   * with `code_free`.
   */
  | { sign_in_changed: SignInStep }
  /** A sign-in has ended: with the account it added, or with why it did not work. */
  | {
      sign_in_done: {
        id: string;
        provider: string;
        account?: Account | null;
        error?: string | null;
        /** How it was added, when not as asked (signed in as somebody else than the account elsewhere: added as its own). */
        note?: string | null;
      };
    }
  /** The subscriptions the user has elsewhere and not here changed. */
  | { accounts_elsewhere: AccountElsewhere[] }
  /** Something of the shared set changed through the engine (for the link to Connect). */
  | { shared_changed: Record<string, never> }
  /** What git says while a clone goes on: a line of its progress. */
  | { project_clone_said: { id: string; text: string } }
  /** The GitHub accounts changed (capability `github_accounts`). Sent only to a window that has asked for them. */
  | { github_accounts: GithubAccount[] }
  /**
   * A project's servers changed, all of them as they are now (capability
   * `project_servers`). Sent only to a window that has asked for servers.
   */
  | { servers: { project: string; servers: ServerInfo[] } }
  /**
   * This computer's secrets or their lock changed, all of it as it is now
   * (capability `secrets`). Sent only to a window that has asked for secrets.
   */
  | { secrets: SecretList }
  /** A clone has ended: with the folder the project is in now, or with why it is not. */
  | { project_clone_done: { id: string; path?: string | null; error?: string | null } }
  /** What is said while a project is packed (`project_pack`): Octet's own lines, and what was left out. */
  | { project_pack_said: { id: string; text: string } }
  /** Packing has ended: with what the project is, or with why it was not packed. */
  | { project_pack_done: { id: string; about?: ProjectSent | null; error?: string | null } }
  /**
   * A picture of a tab this window follows (`jpeg`: base64). The next one comes only
   * after this one was acknowledged (`browser_ack` with this `seq`). `sharp`: the still
   * after the page settled; else a smaller, rougher one while it changes.
   */
  | { browser_frame: { thread: string; tab: string; seq: number; width: number; height: number; sharp?: boolean; jpeg: string } }
  /** A thread's tabs, whenever they change (to every window); `current` is the AI's tab. */
  | { browser_tabs: { thread: string; tabs?: BrowserTab[]; current?: string | null } }
  /** The state of a thread's browser, whenever it changes (to every window). */
  | { browser_state: BrowserState }
  /** How the download of a browser goes on that computer: a few times a second, and once at its end (to every window). */
  | { browser_install: BrowserInstall }
  /**
   * A sign-in terminal of this window (`sign_in_terminal`) has ended, with
   * its program's exit code when it had one (0: signed in).
   */
  | { terminal_ended: { id: string; code?: number | null } }
  /** What the engine knows of a thread's branch and pull request changed (to every window). */
  | { thread_git: ThreadGit }
  /** What the engine knows of a program changed: its version, the newest, whether it is being updated or can be (to every window). */
  | { provider_version: ProviderVersion }
  /** How an update goes, to the window that asked. */
  | { provider_update: ProviderUpdateProgress }
  /** Octet's own update status changed on that computer (capability `self_update`, to every window). */
  | { octet_update: OctetUpdateStatus }
  /** A thread's unsent draft changed or was cleared (capability `draft_sync`, to every window). */
  | { thread_draft: { thread: string; draft?: ThreadDraft | null } }
  /** A delegated sub-agent never started or stayed silent for the watchdog limit. */
  | { helper_silent: { parent: string; child: string; title: string; silent_secs: number; started: boolean } }
  /** A thread's Computer Use state changed (capability `computer_use`). */
  | { computer_state: { thread: string; state: ComputerState } }
  /** A live preview frame for a thread's Computer Use session (`computer_follow`, acknowledged with `computer_frame_ack`). */
  | {
      computer_frame: {
        thread: string;
        seq: number;
        width: number;
        height: number;
        window: string;
        mime: string;
        data: string;
      };
    }
  /** High-visibility indicator that Computer Use is actively controlling a window on this computer (or has stopped). */
  | { computer_alert: ComputerAlert };

// ───────────────────────── Octet Connect (see `src-tauri/src/connect.rs`) ─────────────────────────

/** A computer of the user's Connect that runs threads. */
export interface MachineInfo {
  /** Its device id: what `request` and `capabilities` are given to reach it. */
  id: string;
  name: string;
  /** It is connected to Connect right now. */
  online: boolean;
  /** The version of Octet there; empty while it is not known. */
  version: string;
  /** What its engine can do, by name. */
  capabilities: string[];
  last_seen: string | null;
  /** This computer itself. */
  here: boolean;
  /**
   * This window's line to its engine. `up`: requests reach it. `down`: the
   * machine is connected to Connect, this window not (yet) to it. `off`:
   * the machine is not connected to Connect.
   */
  reach: "up" | "down" | "off";
  /** The sentence when it is down. */
  why: string | null;
  /** Connect holds a copy of its conversations, which can be read while it cannot answer itself. */
  copy: boolean;
  /** It is connected but lets no other device in: a line to it reads Connect's copy. */
  closed: boolean;
  /**
   * What this window's line to it reads while that line is up: its own
   * engine, or Connect's copy of its conversations (it is off or closed;
   * only reading works, and `capabilities(machine)` gives `["mirror"]`).
   * `null` while the line is not up. This computer: always `machine`.
   */
  reading: "machine" | "copy" | null;
}

/** An item and one sentence about it. */
export interface SharedNote {
  kind: string;
  name: string;
  why: string;
}

/** How this computer stands with what the user's computers have in common, as its link to Connect says it. */
export interface SharedHere {
  state: "in_step" | "catching_up" | "off";
  /** Why it does not take part, or what it waits for. */
  why: string | null;
  /** Here, but cannot be shared. */
  unfit: SharedNote[];
  /** Arrived, but could not be taken in here. */
  failed: SharedNote[];
  /** Changed here, but Connect did not take it. */
  refused: SharedNote[];
}

/** What the user's computers have in common, as Connect holds it (`connectShared`). */
export interface SharedOverview {
  /** Every item, deleted ones included. */
  items: { kind: string; name: string; deleted: boolean; by: string; at: string }[];
  /** Versions kept beside an item after two changes met, oldest first. */
  kept: {
    /** What `connectSharedUse` and `connectSharedDrop` are given. */
    id: string;
    kind: string;
    name: string;
    /** Whose version it is, and when that computer changed it. */
    by: string;
    at: string;
    /** Whose change it lost to. */
    lost_to: string;
    /** What it lost to was a deletion. */
    lost_to_deletion: boolean;
    /**
     * It lost because its computer met the others for the first time (what they had was there
     * first), not because the other change was later. `null` (or absent) for a version kept by a
     * Connect from before Connect said so.
     */
    newcomer?: boolean | null;
  }[];
}

/** A file to attach to a message of a thread on another computer: a path on this computer (from the file dialog or a drop), or a name with its data (a pasted picture). `id`: what `uploadProgress` calls it. */
export type AttachSource = { id?: string; path: string } | { id?: string; name: string; data: string };

/** Everything the app knows about Connect. */
export interface ConnectInfo {
  /** Which Connect this computer joined, and as whom; `null` when none. */
  joined: { address: string; name: string; device: string; machine: boolean } | null;
  /**
   * This window's connection to Connect. `none`: not joined. `down`: not
   * connected, Octet keeps trying. `stopped`: not connected and not trying
   * any more (`why` says what to do). `waiting`: connected, but this device
   * has not been let in yet (`code`).
   */
  state: "none" | "connecting" | "up" | "down" | "stopped" | "waiting";
  why: string | null;
  /** What this computer may do on the others; `null` while it is not known. */
  rights: "everything" | "look" | null;
  /** Connect itself runs on this computer. */
  hub: boolean;
  /** The computers that run threads, this one among them when it does. */
  machines: MachineInfo[];
  /** This computer and the shared set, while its link runs and has said it; `null` until then. */
  shared: SharedHere | null;
  /** The key for sharing secrets: this computer has it, or waits for it; `null` while it does not take part. */
  secrets: "has_key" | "waiting" | null;
  /**
   * While this device waits to be let in: the code the device that lets it
   * in shows too (`K7QM-2XFD`). It stays while the line is down meanwhile,
   * and goes once it is in. Missing from an older program: none.
   */
  code?: string | null;
  /**
   * For a device that may do everything: the devices that wait to be let
   * in, the one that asked first first. Missing from an older program, and
   * empty from a Connect of before letting in.
   */
  asking?: ConnectAsking[];
  /**
   * How Connect said new devices come in, while connected (in its welcome,
   * and whenever it changed since). The page asks `connectGate` again when
   * it changes. Missing from an older program, `null` from an older Connect.
   */
  letting_in?: { approval: boolean; public: boolean } | null;
  /**
   * This device waited and was not let in (refused, or nobody let it in in
   * time): Connect's sentence. It is no part of that Connect any more
   * (`joined` is `null`) and can join again.
   */
  refused?: string | null;
}

/** A device that waits to be let in, as a device that may do everything is told. */
export interface ConnectAsking {
  /** Its id: what `connectLetIn` and `connectRefuse` are given. */
  device: string;
  name: string;
  /** It runs threads for the others (a computer); otherwise it is a window onto them. */
  machine: boolean;
  /** What it may do once it is let in. */
  rights: "everything" | "look";
  /** The code that device shows: let it in only when the two agree. */
  code: string;
  since: string;
  /** It is in already, may only look, and asks to do everything. */
  already_in?: boolean;
}

/** The phone app only: whether the phone stays connected for notifications (`stayConnected`). */
export interface StayConnected {
  on: boolean;
  /** Turning it on was refused: Android does not let Octet show notifications. */
  refused: boolean;
}

/** The phone app only: what a tap on one of the phone's notifications asked for (`notificationOpened`). */
export interface NotificationTap {
  /** The machine's device id. */
  machine: string;
  /** The thread there; `null`: the alert named none (the app just opens). */
  thread: string | null;
}

/** How new devices come into the Connect (`connectGate`). What is not known is `null`, and is not said. */
export interface ConnectGate {
  /** A new device has to be let in after its pairing link. */
  approval: boolean | null;
  /** Connect's address is reachable from the whole internet (so a new device always has to be let in). */
  public: boolean | null;
  /** The tries Connect refused in the last day: for a device that may do everything. */
  tries: { day: number; last?: string | null; from?: string | null } | null;
}

/** A device that may come into the Connect: a computer, or something that is only a window. */
export interface ConnectDevice {
  id: string;
  name: string;
  /** It runs threads (a computer); otherwise it only looks at the others. */
  machine: boolean;
  rights: "everything" | "look";
  added: string;
  last_seen: string | null;
  online: boolean;
  /** Connect itself runs on this computer: it cannot be removed. Missing from an older program or Connect: not known. */
  hub?: boolean;
  /**
   * It waits to be let in (or, `already_in`, to be let do everything): the
   * code it shows, since when, what it asked for. Missing from a Connect of
   * before letting in.
   */
  waiting?: { code: string; since: string; rights: "everything" | "look"; already_in?: boolean } | null;
}

/**
 * A pairing link for a new device (`connect_pair`): the link as text, and the
 * squares of its QR code, row by row from the top, `true` dark, without the
 * light border the page draws round them. It works once. The page shows it
 * and keeps it nowhere.
 */
export interface ConnectPairing {
  link: string;
  /** Until when Connect takes it (by Connect's clock). */
  expires: string;
  /** For how many minutes it works from now; `null` when the two clocks are too far apart to say. */
  minutes: number | null;
  squares: boolean[][];
}

/** What the program tells the page about itself (see `commands.rs`). */
export interface AppInfo {
  version: string;
  home: string | null;
  providers: ProviderInfo[];
  /** The services an API key can be added for. Missing from an older program: none. */
  api_providers?: ApiProviderInfo[];
  /** The folder Octet keeps its own files in. Missing from an older program. */
  octet_home?: string | null;
  /** What this computer calls itself: its name in a Connect unless another is given. Missing from an older program. */
  computer_name?: string;
  /**
   * The page is in the phone app: there is no engine here, only the user's
   * computers through Connect (`lib/phone.ts`). Missing: a computer.
   */
  phone?: boolean;
  /** Which phone OS runs this phone app (`"android"` or `"ios"`). */
  phone_os?: "android" | "ios";
}

/** What an engine knows of the programs that can be signed in to (the answer to `services`, capability `services`). */
export interface Services {
  providers: ProviderInfo[];
  api_providers: ApiProviderInfo[];
}

/** A program the user signs in to with a subscription. */
export interface ProviderInfo {
  id: string;
  name: string;
  several_accounts: boolean;
  /** Nobody has been able to try it with a real subscription yet. Missing: tried. */
  untried?: boolean;
  /** Its sign-in can be done inside the app. Missing from an older program: in a window of its own. */
  guided_sign_in?: boolean;
}

/** A service Octet talks to itself, with a key the user pastes. */
export interface ApiProviderInfo {
  id: string;
  name: string;
  /** The user has to say where the service is. */
  needs_base_url: boolean;
}
