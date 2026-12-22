// Clear trouble cards for Antigravity's own service and account errors.

import type { ErrorKind } from "./types";

export interface TroubleCard {
  title: string;
  body: string;
  hint: string;
  tone: "capacity" | "paused" | "subscription";
}

const CLEAN_CAPACITY =
  "Google is out of capacity for this model right now. Try again shortly or pick another model.";
const CLEAN_PAUSED =
  "Google paused this Antigravity account. Check your Google account status before trying again.";
const CLEAN_SUBSCRIPTION = "This Google account does not have an active Antigravity subscription.";

const CAPACITY_CARD: TroubleCard = {
  title: "Google is out of capacity",
  body: "Google's servers are temporarily full for this model.",
  hint: "Wait a moment and try again, or switch to another model.",
  tone: "capacity",
};

const PAUSED_CARD: TroubleCard = {
  title: "Google paused this account",
  body: "Google restricted or paused this Antigravity account.",
  hint: "Check your Google account status or switch to another provider.",
  tone: "paused",
};

const SUBSCRIPTION_CARD: TroubleCard = {
  title: "Antigravity subscription needed",
  body: "This Google account does not have an active Antigravity plan.",
  hint: "Check your Google plan or sign in with another account.",
  tone: "subscription",
};

const PAUSED_NEEDLES = [
  "google paused this antigravity account",
  "account has been suspended",
  "account suspended",
  "account is suspended",
  "account paused",
  "account is paused",
  "account restricted",
  "account has been disabled",
  "violation of terms",
  "terms of service",
  "abuse detected",
  "permanently disabled",
];

const SUBSCRIPTION_NEEDLES = [
  "does not have an active antigravity subscription",
  "subscription_required",
  "not eligible for antigravity",
  "no active subscription",
  "requires an active subscription",
];

const PERSONAL_QUOTA_NEEDLES = [
  "individual quota reached",
  "exceeded your current quota",
  "quota exceeded",
  "usage limit",
  "limit reached",
  "hit your limit",
];

const CAPACITY_NEEDLES = [
  "google is out of capacity",
  "model_capacity_exhausted",
  "no capacity available",
  "out of capacity",
  "at capacity",
  "insufficient capacity",
];

/**
 * Recognises Antigravity's own service and account troubles (both Octet's
 * clean messages and raw Google errors from older logs or engines).
 * Returns `null` for ordinary errors and personal quota limits.
 */
export function troubleCardFor(message: string, kind: ErrorKind): TroubleCard | null {
  if (kind === "auth" || kind === "offline") return null;
  const lower = message.toLowerCase();
  if (PAUSED_NEEDLES.some((needle) => lower.includes(needle))) {
    return PAUSED_CARD;
  }
  if (SUBSCRIPTION_NEEDLES.some((needle) => lower.includes(needle))) {
    return SUBSCRIPTION_CARD;
  }
  if (
    kind !== "limit" &&
    !PERSONAL_QUOTA_NEEDLES.some((needle) => lower.includes(needle)) &&
    CAPACITY_NEEDLES.some((needle) => lower.includes(needle))
  ) {
    return CAPACITY_CARD;
  }
  return null;
}

/**
 * Whether `message` carries extra detail beyond Octet's own clean trouble
 * sentences (e.g. a raw error or reset time from an older engine/log).
 */
export function hasExtraTroubleDetail(message: string): boolean {
  const trimmed = message.trim();
  return trimmed !== "" && trimmed !== CLEAN_CAPACITY && trimmed !== CLEAN_PAUSED && trimmed !== CLEAN_SUBSCRIPTION;
}
