// High-confidence detection of pasted API keys and tokens in the composer.
//
// Detected credentials are replaced with `$secret(name)` placeholders before
// entering unsent drafts or synced state so raw secrets never hit disk, logs,
// or `events.jsonl`. This module NEVER logs any raw secret value.

export interface PastedSecretMatch {
  start: number;
  end: number;
  rawValue: string;
  masked: string;
  suggestedName: string;
}

const TOKEN_BOUNDARY = /[A-Za-z0-9_-]/;

interface PatternSpec {
  regex: RegExp;
  suggestedName: string;
}

const TOKEN_PATTERNS: readonly PatternSpec[] = [
  // Anthropic keys must be checked before OpenAI `sk-...` so `sk-ant-...` maps to `anthropic-key`.
  { regex: /sk-ant-[A-Za-z0-9_-]{20,}/g, suggestedName: "anthropic-key" },
  { regex: /sk-(?:proj-|svcacct-)?[A-Za-z0-9_-]{24,}/g, suggestedName: "openai-key" },
  { regex: /(?:(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{30,})/g, suggestedName: "github-token" },
  { regex: /AIza[0-9A-Za-z_-]{35}/g, suggestedName: "google-api-key" },
  { regex: /xai-[A-Za-z0-9_-]{24,}/g, suggestedName: "xai-key" },
  { regex: /AKIA[0-9A-Z]{16}/g, suggestedName: "aws-access-key" },
];

const ENV_LINE_PATTERN = /^([A-Z][A-Z0-9_]*(?:KEY|TOKEN|SECRET|PASSWORD))=([^\s'"]{12,})$/;

const KNOWN_PREFIXES = [
  "sk-ant-",
  "sk-proj-",
  "sk-svcacct-",
  "github_pat_",
  "ghp_",
  "gho_",
  "ghu_",
  "ghs_",
  "ghr_",
  "AIza",
  "xai-",
  "AKIA",
  "sk-",
] as const;

/**
 * Normalize an arbitrary label or env var name into a valid Octet secret name
 * matching `octet_accounts::secrets::check_secret_name`:
 * 1..=63 characters of `[a-z0-9-]`, starting with `[a-z0-9]`.
 */
export function normalizeSecretName(raw: string): string {
  const cleaned = raw
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 63)
    .replace(/-+$/g, "");
  return cleaned.length > 0 ? cleaned : "secret";
}

/** Produce a safe masked preview of a credential (e.g. `sk-ant-…9f2a`). */
export function maskSecret(rawValue: string): string {
  if (rawValue.length <= 6) return "••••";
  const tail = rawValue.slice(-4);
  for (const prefix of KNOWN_PREFIXES) {
    if (rawValue.startsWith(prefix) && rawValue.length > prefix.length + 4) {
      return `${prefix}…${tail}`;
    }
  }
  const headLen = rawValue.length >= 12 ? 4 : 2;
  return `${rawValue.slice(0, headLen)}…${tail}`;
}

function overlaps(aStart: number, aEnd: number, bStart: number, bEnd: number): boolean {
  return aStart < bEnd && bStart < aEnd;
}

function hasCleanBoundaries(text: string, start: number, end: number): boolean {
  const before = start > 0 ? text[start - 1]! : "";
  const after = end < text.length ? text[end]! : "";
  if (before !== "" && TOKEN_BOUNDARY.test(before)) return false;
  if (after !== "" && TOKEN_BOUNDARY.test(after)) return false;
  return true;
}

function makeUniqueName(base: string, used: Set<string>): string {
  const normalized = normalizeSecretName(base);
  if (!used.has(normalized)) {
    used.add(normalized);
    return normalized;
  }
  for (let i = 2; i < 1000; i++) {
    const suffix = `-${i}`;
    const candidate = `${normalized.slice(0, 63 - suffix.length).replace(/-+$/g, "")}${suffix}`;
    if (!used.has(candidate)) {
      used.add(candidate);
      return candidate;
    }
  }
  return normalized;
}

/**
 * Scan pasted text for high-confidence API keys, tokens, and `.env` secret
 * assignments. Returns non-overlapping matches sorted by start offset.
 */
export function detectPastedSecrets(text: string): PastedSecretMatch[] {
  if (!text) return [];

  const rawMatches: Array<{ start: number; end: number; rawValue: string; baseName: string }> = [];

  for (const spec of TOKEN_PATTERNS) {
    spec.regex.lastIndex = 0;
    let match: RegExpExecArray | null;
    while ((match = spec.regex.exec(text)) !== null) {
      const start = match.index;
      const rawValue = match[0];
      const end = start + rawValue.length;
      if (!hasCleanBoundaries(text, start, end)) continue;
      if (rawMatches.some((existing) => overlaps(existing.start, existing.end, start, end))) continue;
      rawMatches.push({ start, end, rawValue, baseName: spec.suggestedName });
    }
  }

  // Check `.env` secret lines (`KEY=value`).
  let offset = 0;
  const lines = text.split("\n");
  for (let i = 0; i < lines.length; i++) {
    const rawLine = lines[i]!;
    const line = rawLine.endsWith("\r") ? rawLine.slice(0, -1) : rawLine;
    const envMatch = ENV_LINE_PATTERN.exec(line);
    if (envMatch) {
      const envKey = envMatch[1]!;
      const envVal = envMatch[2]!;
      if (!envVal.startsWith("$")) {
        const valStart = offset + envKey.length + 1;
        const valEnd = valStart + envVal.length;
        if (!rawMatches.some((existing) => overlaps(existing.start, existing.end, valStart, valEnd))) {
          rawMatches.push({ start: valStart, end: valEnd, rawValue: envVal, baseName: envKey });
        }
      }
    }
    offset += rawLine.length + 1;
  }

  rawMatches.sort((a, b) => a.start - b.start);

  const usedNames = new Set<string>();
  return rawMatches.map((item) => ({
    start: item.start,
    end: item.end,
    rawValue: item.rawValue,
    masked: maskSecret(item.rawValue),
    suggestedName: makeUniqueName(item.baseName, usedNames),
  }));
}

/** Replace each detected secret span with `$secret(<suggestedName>)`. */
export function replaceSecretsWithPlaceholders(text: string, matches: readonly PastedSecretMatch[]): string {
  if (matches.length === 0) return text;
  let out = "";
  let cursor = 0;
  for (const m of matches) {
    if (m.start < cursor) continue;
    out += text.slice(cursor, m.start);
    out += `$secret(${m.suggestedName})`;
    cursor = m.end;
  }
  out += text.slice(cursor);
  return out;
}
