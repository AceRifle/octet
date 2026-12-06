// Which mark stands for a provider (components/ProviderIcon.tsx draws it):
// the provider's own where T3 Code draws one, else two letters. No screen in
// here, so it is tested on its own.

/** The marks there are (components/providerMarks.ts, and Antigravity's picture). */
export type ProviderMarkName =
  | "claude"
  | "openai"
  | "anthropic"
  | "antigravity"
  | "cursor"
  | "opencode"
  | "github"
  | "grok"
  | "openrouter"
  | "ollama";

/** A provider's mark, or the two letters drawn where it has none. */
export type ProviderMarkChoice = { readonly mark: ProviderMarkName } | { readonly letters: string };

/**
 * Octet's provider ids (crates/octet-backend/src/provider.rs: the programs,
 * and the API-key providers with or without their `-api`) to a mark. GitHub
 * Copilot is named by GitHub's mark, xAI's API by Grok's.
 */
const MARK_OF: Readonly<Record<string, ProviderMarkName>> = {
  claude: "claude",
  codex: "openai",
  openai: "openai",
  "openai-api": "openai",
  anthropic: "anthropic",
  "anthropic-api": "anthropic",
  antigravity: "antigravity",
  cursor: "cursor",
  opencode: "opencode",
  copilot: "github",
  grok: "grok",
  xai: "grok",
  "xai-api": "grok",
  openrouter: "openrouter",
  ollama: "ollama",
};

/** The mark of a provider; `name`: what it is called, for the letters of one without a mark. */
export function providerMark(provider: string, name?: string | null): ProviderMarkChoice {
  const mark = MARK_OF[provider.trim().toLowerCase()];
  if (mark !== undefined) return { mark };
  const called = (name ?? "").trim();
  return { letters: initials(called !== "" ? called : provider) };
}

/**
 * Two letters for a name, as T3 Code makes them: the first letters of its
 * first two words ("Gemini API" is GA); a single word gives its first two
 * ("Kimi" is KI), a word in camel case splits at its humps ("OpenAI" is OA).
 * Punctuation parts words ("moonshot-api" is MA).
 */
export function initials(label: string): string {
  const toWords = (text: string) =>
    text
      .split(/\s+/u)
      .map((word) => word.replace(/^['’]+|['’]+$/gu, ""))
      .filter(Boolean);
  let words = toWords(label.replace(/[^\P{P}'’]+/gu, " "));
  if (words.length === 1) words = toWords(words[0]!.replace(/(\p{Ll})(\p{Lu})/gu, "$1 $2"));
  if (words.length === 0) return "";
  if (words.length === 1) return Array.from(words[0]!).slice(0, 2).join("").toUpperCase();
  return words
    .slice(0, 2)
    .map((word) => Array.from(word)[0]?.toUpperCase() ?? "")
    .join("");
}
