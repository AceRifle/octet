// Prompt-cache-aware idle compaction hint for long Claude threads.
//
// On long Claude threads (>= 200k tokens), sending a follow-up turn after
// Claude's prompt cache has expired (60 min on subscriptions, 5 min on API
// keys) forces a full cold-cache rewrite of the entire context. This helper
// detects when a thread qualifies and whether its prompt cache has expired.

import type { ThreadSnapshot } from "./types";

export const CLAUDE_IDLE_COMPACT_MIN_TOKENS = 200_000;
export const CLAUDE_SUBSCRIPTION_TTL_MINUTES = 60;
export const ANTHROPIC_API_TTL_MINUTES = 5;

export interface ClaudeCacheExpiry {
  expired: boolean;
  contextUsed: number;
  ttlMinutes: number;
}

/** Prompt cache TTL in minutes for Claude providers, or `null` for other providers. */
export function claudeCacheTtlMinutes(provider: string): number | null {
  if (provider === "claude") return CLAUDE_SUBSCRIPTION_TTL_MINUTES;
  if (provider === "anthropic-api") return ANTHROPIC_API_TTL_MINUTES;
  return null;
}

/**
 * Check whether an idle, non-archived, non-side-question Claude thread with
 * >= 200k context tokens has an expired prompt cache.
 *
 * Returns `null` when the thread does not qualify (wrong provider, busy,
 * archived, side question, < 200k tokens, or missing `last_turn_completed_at`).
 * Otherwise returns `{ expired, contextUsed, ttlMinutes }`.
 */
export function isClaudeCacheExpired(thread: ThreadSnapshot, nowMs: number): ClaudeCacheExpiry | null {
  if (thread.meta.status !== "idle") return null;
  if (thread.meta.archived) return null;
  if (thread.meta.side_of) return null;

  const ttlMinutes = claudeCacheTtlMinutes(thread.meta.target.provider);
  if (ttlMinutes === null) return null;

  const contextUsed = thread.usage?.context_used ?? 0;
  if (contextUsed < CLAUDE_IDLE_COMPACT_MIN_TOKENS) return null;

  const completedAt = thread.meta.last_turn_completed_at;
  if (!completedAt) return null;

  const completedMs = Date.parse(completedAt);
  if (Number.isNaN(completedMs)) return null;

  const expired = nowMs - completedMs >= ttlMinutes * 60_000;
  return { expired, contextUsed, ttlMinutes };
}

/** Format a token count compactly for the idle compaction chip (e.g. "245k", "1.2M"). */
export function formatTokenCount(tokens: number): string {
  if (tokens >= 1_000_000) {
    return `${(tokens / 1_000_000).toFixed(1).replace(/\.0$/, "")}M`;
  }
  if (tokens >= 1_000) {
    return `${Math.round(tokens / 1_000)}k`;
  }
  return String(tokens);
}
