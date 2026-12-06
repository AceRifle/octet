// Small pieces of wording shared by the screens. Kept the same as the
// terminal window's (`crates/octet-cli/src/common.rs`).

import { withEffortInForce } from "./profilerows";
import type {
  Account,
  AccountSpend,
  PermissionMode,
  Profile,
  ProviderCatalog,
  RateWindow,
  Target,
  ThreadStatus,
  Usage,
} from "./types";

/** `5m ago`. */
export function ago(when: string, now = Date.now()): string {
  const seconds = Math.max(0, Math.floor((now - Date.parse(when)) / 1000));
  if (seconds < 60) return "just now";
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m ago`;
  if (seconds < 86_400) return `${Math.floor(seconds / 3600)}h ago`;
  return `${Math.floor(seconds / 86_400)}d ago`;
}

/** The same, short enough for the thread list: `5m`. */
export function agoShort(when: string, now = Date.now()): string {
  const text = ago(when, now);
  return text === "just now" ? "now" : text.replace(" ago", "");
}

/** `in 2h 5m`, or `now` when the moment has passed. */
export function until(when: string, now = Date.now()): string {
  const minutes = Math.floor((Date.parse(when) - now) / 60_000);
  if (minutes <= 0) return "now";
  if (minutes < 60) return `in ${minutes}m`;
  if (minutes < 1440) return `in ${Math.floor(minutes / 60)}h ${minutes % 60}m`;
  return `in ${Math.floor(minutes / 1440)}d`;
}

export function isExhausted(account: Account, now = Date.now()): boolean {
  return account.exhausted_until !== null && Date.parse(account.exhausted_until) > now;
}

/** A limit whose reset time has passed: what was read no longer holds (shown as not known, or left out). */
export function isStale(window: RateWindow, now = Date.now()): boolean {
  return window.resets_at !== null && Date.parse(window.resets_at) <= now;
}

/** An account's limits that still hold (those read before they reset are left out). */
export function freshWindows(account: Account, now = Date.now()): RateWindow[] {
  return account.usage.filter((window) => !isStale(window, now));
}

/** Convert a provider's used percentage (0–100) into remaining percentage (0–100). */
export function remainingPercent(usedPercent: number): number {
  return Math.max(0, Math.min(100, 100 - usedPercent));
}

/** Format a monetary amount with its currency symbol, matching CLI `format_money` and `costText`. */
export function formatMoney(amount: number, currency?: string): string {
  const value = Number.isFinite(amount) ? Math.max(0, amount) : 0;
  const code = (currency ?? "").trim().toUpperCase();
  const prefix = code === "" || code === "USD" ? "$" : code === "CNY" ? "¥" : `${code} `;
  if (value > 0 && value < 0.01) return `<${prefix}0.01`;
  return `${prefix}${value.toFixed(2)}`;
}

/**
 * One API-key account's spend or balance in plain words:
 * - `used` + `limit > 0` -> `"Used $12.34 / $50.00"`
 * - `used` only -> `"Used $12.34"`
 * - `remaining` only -> `"$42.50 left"`
 */
export function spendSummary(spend: AccountSpend | null | undefined): string | null {
  if (spend === null || spend === undefined) return null;
  const used = typeof spend.used === "number" && Number.isFinite(spend.used) && spend.used >= 0 ? spend.used : null;
  const limit = typeof spend.limit === "number" && Number.isFinite(spend.limit) && spend.limit > 0 ? spend.limit : null;
  const remaining =
    typeof spend.remaining === "number" && Number.isFinite(spend.remaining) && spend.remaining >= 0
      ? spend.remaining
      : null;
  if (used !== null && limit !== null) {
    return `Used ${formatMoney(used, spend.currency)} / ${formatMoney(limit, spend.currency)}`;
  }
  if (used !== null) {
    return `Used ${formatMoney(used, spend.currency)}`;
  }
  if (remaining !== null) {
    return `${formatMoney(remaining, spend.currency)} left`;
  }
  return null;
}

/** One account's usage in a few words, e.g. `5 hour 58% left · weekly 90% left`; a limit that has reset since it was read is left out. */
export function usageSummary(account: Account, now = Date.now()): string {
  if (account.paused) return "set aside (not used until you resume it)";
  if (account.exhausted_until !== null && isExhausted(account, now)) {
    return `limit reached, back ${until(account.exhausted_until, now)}`;
  }
  const parts = freshWindows(account, now).map((window) =>
    window.used_percent === null ? window.name : `${window.name} ${Math.round(remainingPercent(window.used_percent))}% left`,
  );
  if (parts.length > 0) return parts.join(" · ");
  const spend = spendSummary(account.spend);
  if (spend !== null) return spend;
  return "no usage reported yet";
}

/** An account in a few words, for a list to choose from. */
export function accountSummary(account: Account, now = Date.now()): string {
  if (account.kind !== "api_key") {
    return account.identity ? `${account.identity} · ${usageSummary(account, now)}` : usageSummary(account, now);
  }
  // A key has no sign-in, and its service rarely reports usage.
  const quiet =
    !account.paused &&
    !isExhausted(account, now) &&
    freshWindows(account, now).length === 0 &&
    spendSummary(account.spend) === null;
  return quiet ? "API key" : `API key · ${usageSummary(account, now)}`;
}

export const STATUS_WORD: Record<ThreadStatus, string> = {
  idle: "idle",
  running: "working",
  waiting_approval: "needs you",
  error: "error",
};

/** Said wherever something cannot be done while the AI is at work. */
export const WAIT_FOR_AI = "Wait until the AI has finished, or stop it first.";

export const PERMISSIONS: { mode: PermissionMode; label: string; about: string }[] = [
  { mode: "ask", label: "Ask every time", about: "Asks before changing files or running commands" },
  { mode: "accept_edits", label: "Auto-accept edits", about: "File edits go through; commands still ask" },
  { mode: "plan", label: "Plan first", about: "Only reads until you approve its plan" },
  { mode: "full_auto", label: "Full auto", about: "No questions asked" },
];

export function permissionLabel(mode: PermissionMode): string {
  return PERMISSIONS.find((entry) => entry.mode === mode)?.label ?? mode;
}

/** The last part of a folder path, for showing a project by name. */
export function folderName(path: string): string {
  const parts = path.split(/[\\/]+/).filter((part) => part !== "");
  return parts[parts.length - 1] ?? path;
}

/** A path with the home folder shortened to `~`. */
export function shortPath(path: string, home: string | null): string {
  if (home && path.toLowerCase().startsWith(home.toLowerCase())) {
    const rest = path.slice(home.length);
    if (rest === "" || rest.startsWith("\\") || rest.startsWith("/")) return "~" + rest;
  }
  return path;
}

/**
 * A path as it is shown. `~` stands for this computer's home folder, so it
 * is only used for a path of this computer (`here`): a path of another
 * computer is shown whole, also when it happens to start the same way.
 */
export function pathShown(path: string, home: string | null, here: boolean): string {
  return here ? shortPath(path, home) : path;
}

/**
 * A file inside a folder, written the way the folder is: the changed files
 * of a review are named with `/` whatever the computer uses.
 */
export function joinPath(folder: string, inside: string): string {
  const slash = folder.includes("\\") ? "\\" : "/";
  const base = folder.replace(/[\\/]+$/, "");
  const rest = inside.split(/[\\/]+/).filter((part) => part !== "");
  return [base, ...rest].join(slash);
}

export function providerName(catalog: readonly ProviderCatalog[], provider: string): string {
  return catalog.find((entry) => entry.provider === provider)?.name ?? provider;
}

export function modelName(catalog: readonly ProviderCatalog[], target: Target): string {
  const shown = asListed(catalog, target);
  const models = catalog.find((entry) => entry.provider === shown.provider)?.models ?? [];
  return models.find((model) => model.id === shown.model)?.name ?? shown.model;
}

/** The thinking levels a model id can end on, as Antigravity's variants do. */
const LEVELS = ["low", "medium", "high", "xhigh"];

/** Bare Claude family aliases saved by older threads/drafts before exact versioned IDs. */
const CLAUDE_FAMILY_ALIASES = new Set(["opus", "fable", "mythos", "sonnet", "haiku"]);

function stripClaudeContextSuffix(id: string): string {
  return id.replace(/\[1m\]$/iu, "");
}

/**
 * A thread kept on a model the list no longer has — either a legacy Claude
 * alias / `[1m]` variant or one of Antigravity's `-level` variants — as the
 * list has it. What the thread keeps is not changed; any other target is
 * returned as it is.
 */
export function asListed(catalog: readonly ProviderCatalog[], target: Target): Target {
  const models = catalog.find((entry) => entry.provider === target.provider)?.models ?? [];
  if (models.some((model) => model.id === target.model)) return target;
  if (target.provider === "claude") {
    const targetBase = stripClaudeContextSuffix(target.model).toLowerCase();
    const baseMatch = models.find((model) => stripClaudeContextSuffix(model.id).toLowerCase() === targetBase);
    if (baseMatch !== undefined) return { ...target, model: baseMatch.id };
    const lower = target.model.toLowerCase();
    if (lower === "default") {
      const fallback = models.find((model) => model.is_default) ?? models[0];
      if (fallback !== undefined) return { ...target, model: fallback.id };
    } else if (CLAUDE_FAMILY_ALIASES.has(lower)) {
      const prefix = `claude-${lower}-`;
      const familyMatch = models.find((model) => model.id.toLowerCase().startsWith(prefix));
      if (familyMatch !== undefined) return { ...target, model: familyMatch.id };
    }
  }
  const dash = target.model.lastIndexOf("-");
  if (dash <= 0) return target;
  const family = target.model.slice(0, dash);
  const level = target.model.slice(dash + 1);
  const listed = models.find((model) => model.id === family);
  if (!LEVELS.includes(level) || listed === undefined || !listed.efforts.includes(level)) return target;
  return { ...target, model: family, effort: target.effort ?? level };
}

/**
 * Some programs choose the model themselves and offer just "Default".
 * `true` for that single choice.
 */
export function isProgramsChoice(provider: ProviderCatalog | undefined, model: string): boolean {
  if (!provider || provider.models.length !== 1) return false;
  const only = provider.models[0]!;
  return only.id === model && only.name.trim().toLowerCase() === "default";
}

export const PROGRAMS_CHOICE = "the program's own choice";

/** A model's name in a list of several programs' models: `Default — the program's own choice`. */
export function modelChoiceName(provider: ProviderCatalog, model: { id: string; name: string }): string {
  return isProgramsChoice(provider, model.id) ? `${model.name} — ${PROGRAMS_CHOICE}` : model.name;
}

/** The options that are switched on, by their labels. */
export function optionLabels(catalog: readonly ProviderCatalog[], target: Target): string[] {
  const models = catalog.find((entry) => entry.provider === target.provider)?.models ?? [];
  const known = models.find((model) => model.id === target.model)?.options ?? [];
  return Object.entries(target.options ?? {})
    .filter(([, value]) => value === true)
    .map(([key]) => known.find((option) => option.key === key)?.label ?? key);
}

/** `Opus 5.5 · high · fast`. */
export function targetLabel(catalog: readonly ProviderCatalog[], kept: Target): string {
  const target = asListed(catalog, kept);
  const provider = catalog.find((entry) => entry.provider === target.provider);
  // "Default" alone says nothing: name the program whose choice it is.
  const parts = isProgramsChoice(provider, target.model)
    ? [provider!.name, modelName(catalog, target).toLowerCase()]
    : [modelName(catalog, target)];
  if (target.effort) parts.push(target.effort);
  parts.push(...optionLabels(catalog, target).map((label) => label.toLowerCase()));
  return parts.join(" · ");
}

export function profileSummary(catalog: readonly ProviderCatalog[], profile: Profile): string {
  return profile.rows.map((row) => profileRowLabel(catalog, row)).join("  →  ");
}

/** A profile's row as it is said: with the effort in force (its own, else the model's default). */
export function profileRowLabel(catalog: readonly ProviderCatalog[], row: Target): string {
  return targetLabel(catalog, withEffortInForce(catalog, row));
}

/** How full the model's memory is, 0–100, when the provider reports it. */
export function contextPercent(usage: Usage | null): number | null {
  if (!usage || !usage.context_used || !usage.context_window) return null;
  return Math.min(100, Math.floor((usage.context_used * 100) / usage.context_window));
}

/** `12.3k`. */
export function compactNumber(value: number): string {
  if (value < 1000) return String(value);
  if (value < 1_000_000) return `${(value / 1000).toFixed(value < 10_000 ? 1 : 0)}k`;
  return `${(value / 1_000_000).toFixed(1)}M`;
}
