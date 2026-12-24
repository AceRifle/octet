// Dictation, the parts that are plain reckoning: where speech is turned into
// text, which speech models are suggested and which one a dictation uses,
// where the words go in the message box, how the sound is made ready, and
// the steps a dictation goes through.
// Nothing here touches the page, the microphone or the store.

import { onIos } from "./phone";
import type { Account, SpeechModel } from "./types";

// ───────────────────────── languages ─────────────────────────

/** The languages offered for dictation: English first, then by name. */
export const LANGUAGES: { code: string; name: string }[] = [
  { code: "en", name: "English" },
  { code: "ar", name: "Arabic" },
  { code: "zh", name: "Chinese" },
  { code: "cs", name: "Czech" },
  { code: "da", name: "Danish" },
  { code: "nl", name: "Dutch" },
  { code: "fi", name: "Finnish" },
  { code: "fr", name: "French" },
  { code: "de", name: "German" },
  { code: "el", name: "Greek" },
  { code: "hi", name: "Hindi" },
  { code: "hu", name: "Hungarian" },
  { code: "id", name: "Indonesian" },
  { code: "it", name: "Italian" },
  { code: "ja", name: "Japanese" },
  { code: "ko", name: "Korean" },
  { code: "no", name: "Norwegian" },
  { code: "pl", name: "Polish" },
  { code: "pt", name: "Portuguese" },
  { code: "ro", name: "Romanian" },
  { code: "ru", name: "Russian" },
  { code: "es", name: "Spanish" },
  { code: "sv", name: "Swedish" },
  { code: "tr", name: "Turkish" },
  { code: "uk", name: "Ukrainian" },
];

let cachedLanguageDisplayNames: Intl.DisplayNames | null | undefined;
function getLanguageDisplayNames(): Intl.DisplayNames | null {
  if (cachedLanguageDisplayNames === undefined) {
    try {
      cachedLanguageDisplayNames = new Intl.DisplayNames(["en"], { type: "language", fallback: "code" });
    } catch {
      cachedLanguageDisplayNames = null;
    }
  }
  return cachedLanguageDisplayNames;
}

export function languageName(code: string | null): string {
  if (code === null) return "Any language";
  const offered = LANGUAGES.find((language) => language.code === code)?.name;
  if (offered) return offered;
  // One that is not offered for choosing (the computer's own, perhaps): its English name, or the code as it is.
  try {
    return getLanguageDisplayNames()?.of(code) ?? code;
  } catch {
    return code;
  }
}

/** The two written forms of Norwegian are one language to a speech model. */
const SAME_AS: Record<string, string> = { nb: "no", nn: "no" };

/** Under this name the window keeps the languages the person speaks (a JSON list of codes). */
export const LANGUAGES_KEY = "octet.voice.languages";

/** So many languages can be on the list of the ones a person speaks. */
export const MOST_LANGUAGES = 5;

function offered(codes: readonly unknown[]): string[] {
  const list: string[] = [];
  for (const code of codes) {
    if (list.length === MOST_LANGUAGES) break;
    if (typeof code === "string" && !list.includes(code) && LANGUAGES.some((language) => language.code === code)) {
      list.push(code);
    }
  }
  return list;
}

/**
 * The languages the person speaks, from what was kept: only ones that are
 * offered, each once, five at most. Nothing kept, or nothing of use in it:
 * the computer's languages, or English when it names none that is offered.
 */
export function languagesFrom(text: string | null, computer: readonly string[]): string[] {
  let kept: unknown = null;
  try {
    kept = text === null ? null : JSON.parse(text);
  } catch {
    // Not understood is the same as nothing kept.
  }
  const list = Array.isArray(kept) ? offered(kept) : [];
  if (list.length > 0) return list;
  const own = offered(computer);
  return own.length > 0 ? own : ["en"];
}

/**
 * The language a dictation is in: the one chosen beside the microphone;
 * with none chosen, the only language the person speaks; with several,
 * none (it is worked out from the sound).
 */
export function dictationLanguage(chosen: string | null, spoken: readonly string[]): string | null {
  if (chosen !== null) return chosen;
  return spoken.length === 1 ? spoken[0]! : null;
}

/**
 * The languages offered beside the microphone, for switching quickly: none
 * ("different languages") when the person speaks more than one, then each
 * language they speak, and the one that is chosen when it is none of those.
 */
export function quickLanguages(spoken: readonly string[], chosen: string | null): (string | null)[] {
  const list: (string | null)[] = spoken.length > 1 ? [null, ...spoken] : [...spoken];
  if (chosen !== null && !list.includes(chosen)) list.push(chosen);
  return list;
}

/**
 * The language fixed beside the microphone, after the list of languages the
 * person speaks changed. It is let go of when a language was added (they
 * just said they speak one more, so all of them count again) and when it was
 * taken off the list; otherwise it stays.
 */
export function languageAfter(
  chosen: string | null,
  before: readonly string[],
  after: readonly string[],
): string | null {
  if (chosen === null) return null;
  const added = after.some((code) => !before.includes(code));
  return added || (before.includes(chosen) && !after.includes(chosen)) ? null : chosen;
}

/** A language in short, for a small button: `EN`, `SV`, or `Auto` when it is worked out. */
export function languageShort(code: string | null): string {
  return code === null ? "Auto" : code.toUpperCase();
}

/**
 * The person's own words, from a box with one on each line: trimmed, empty
 * lines dropped, and each word once (the first time it is written).
 */
export function wordsFrom(text: string): string[] {
  const words: string[] = [];
  for (const line of text.split(/\r?\n/)) {
    const word = line.trim();
    if (word !== "" && !words.includes(word)) words.push(word);
  }
  return words;
}

// ───────────────────────── where speech is turned into text ─────────────────────────

/** A service on the internet that turns speech into text, with the person's own API key. */
export type CloudProvider = "openai" | "xai" | "openrouter";

/**
 * Where speech is turned into text: nowhere yet (dictation is off), on this
 * computer, or at a service, with one of the person's API-key accounts
 * (`account`, its id) and, for OpenRouter, the model that was picked.
 */
export type Where =
  | { kind: "off" }
  | { kind: "computer" }
  | { kind: "cloud"; provider: CloudProvider; account: string; model: string | null };

export const OFF: Where = { kind: "off" };

/** Under this name the window keeps the choice (as JSON); nothing kept: dictation is off. */
export const WHERE_KEY = "octet.voice.where";

/** The services, as people know them, and the provider their accounts have in Octet. */
export const SERVICES: readonly { id: CloudProvider; name: string; accounts: string }[] = [
  { id: "openai", name: "OpenAI", accounts: "openai-api" },
  { id: "xai", name: "Grok", accounts: "xai-api" },
  { id: "openrouter", name: "OpenRouter", accounts: "openrouter" },
];

export function serviceName(provider: CloudProvider): string {
  return SERVICES.find((service) => service.id === provider)?.name ?? provider;
}

/** What was kept of the choice. Anything missing or not understood is off. */
export function whereFrom(text: string | null): Where {
  if (text === null) return OFF;
  let kept: unknown;
  try {
    kept = JSON.parse(text);
  } catch {
    return OFF;
  }
  if (typeof kept !== "object" || kept === null) return OFF;
  const { kind, provider, account, model } = kept as Record<string, unknown>;
  if (kind === "computer") return { kind: "computer" };
  if (kind !== "cloud") return OFF;
  const service = SERVICES.find((entry) => entry.id === provider);
  if (!service || typeof account !== "string" || account === "") return OFF;
  if (model !== undefined && model !== null && typeof model !== "string") return OFF;
  return { kind: "cloud", provider: service.id, account, model: typeof model === "string" && model !== "" ? model : null };
}

/**
 * The accounts whose key a service takes: API keys of that service's own
 * provider, without an address of their own (a key for another address must
 * not be sent to the service; the app program refuses it too).
 */
export function fitting<A extends Pick<Account, "kind" | "provider" | "base_url">>(
  accounts: readonly A[],
  provider: CloudProvider,
): A[] {
  const wanted = SERVICES.find((service) => service.id === provider)?.accounts;
  return accounts.filter(
    (account) =>
      account.kind === "api_key" && account.provider === wanted && (account.base_url ?? "").trim() === "",
  );
}

// ───────────────────────── speech models ─────────────────────────

/**
 * The languages of the computer as speech models name them (`sv-SE` is
 * `sv`), each once, in the computer's order, three at most.
 */
export function preferredLanguages(locales: readonly string[]): string[] {
  const list: string[] = [];
  for (const locale of locales) {
    const first = locale.trim().toLowerCase().split(/[-_]/)[0] ?? "";
    const code = SAME_AS[first] ?? first;
    if (code !== "" && !list.includes(code)) list.push(code);
    if (list.length === 3) break;
  }
  return list;
}

/**
 * The languages a model is wanted for: the one a dictation is in; with none
 * ("different languages"), the ones the person speaks (`preferred`), or
 * English when that names none.
 */
export function wantedLanguages(language: string | null, preferred: readonly string[]): string[] {
  if (language !== null) return [language];
  return preferred.length > 0 ? [...preferred] : ["en"];
}

/** The codes a model's list may have for a language: some say `nb` or `nn` for Norwegian. */
function spellings(language: string): string[] {
  return language === "no" ? ["no", "nb", "nn"] : [language];
}

/** Whether a model can write this language. */
export function knows(model: SpeechModel, language: string): boolean {
  return spellings(language).some((code) => model.languages.includes(code));
}

/** How many words in a hundred a model gets wrong in a language, when that was measured. */
function measured(model: SpeechModel, language: string): number | null {
  for (const code of spellings(language)) {
    const figure = model.wrong[code];
    if (typeof figure === "number" && Number.isFinite(figure)) return figure;
  }
  return null;
}

/** A model weighed for the wanted languages. */
interface Scored {
  model: SpeechModel;
  /** Words wrong in a hundred, across the wanted languages (their geometric mean). */
  error: number;
  /** The same, in the language it is worst at. */
  worst: number;
  /** Seconds that 30 seconds of speech take. */
  wait: number;
  /** Mistakes and waiting as one figure: lower is better. */
  cost: number;
}

/** Waiting up to this many seconds costs nothing. */
const NO_WAIT = 3;
/** A model that gets this many words in a hundred wrong is not worth suggesting. */
const TOO_WRONG = 20;

function score(model: SpeechModel, wanted: readonly string[]): Scored | null {
  const figures: number[] = [];
  for (const language of wanted) {
    const figure = knows(model, language) ? measured(model, language) : null;
    if (figure === null) return null;
    figures.push(figure);
  }
  if (figures.length === 0) return null;
  const error = Math.exp(figures.reduce((sum, figure) => sum + Math.log(Math.max(figure, 1e-9)), 0) / figures.length);
  const wait = model.seconds;
  return { model, error, worst: Math.max(...figures), wait, cost: error + 0.5 * Math.max(0, wait - NO_WAIT) };
}

/** The one with the lowest figure; of equals, the one that comes first. */
function lowest(among: readonly Scored[], figure: (entry: Scored) => number): Scored | null {
  let best: Scored | null = null;
  for (const entry of among) if (best === null || figure(entry) < figure(best)) best = entry;
  return best;
}

/** What a model is suggested as. */
export type Badge = "recommended" | "faster" | "accurate";

/** The badges in the order they are shown and used. */
export const BADGES: readonly Badge[] = ["recommended", "faster", "accurate"];

/**
 * Which models are suggested, by id: the one to take, a quicker one and a
 * more accurate one (the rule T3 Code uses). With no language chosen, only
 * models that can tell languages apart, or that write a single one, are
 * thought of. Nothing that was measured for the wanted languages: no badges.
 */
export function picks(
  models: readonly SpeechModel[],
  language: string | null,
  preferred: readonly string[],
): Map<string, Badge> {
  const badges = new Map<string, Badge>();
  const wanted = wantedLanguages(language, preferred);
  const candidates = language !== null ? models : models.filter((model) => model.detects || model.languages.length === 1);
  const scored = candidates.map((model) => score(model, wanted)).filter((entry): entry is Scored => entry !== null);
  if (scored.length === 0) return badges;
  const useful = scored.filter((entry) => entry.worst < TOO_WRONG);
  if (useful.length === 0) {
    const least = lowest(scored, (entry) => entry.worst);
    if (least) badges.set(least.model.id, "recommended");
    return badges;
  }
  const quick = useful.filter((entry) => entry.wait <= 5);
  const best = lowest(quick.length > 0 ? quick : useful, (entry) => entry.cost);
  if (best === null) return badges;
  badges.set(best.model.id, "recommended");

  const quicker = useful.filter((entry) => entry.wait <= 0.8 * best.wait && !badges.has(entry.model.id));
  const soon = quicker.filter((entry) => entry.wait <= 4);
  const faster = soon.length > 0 ? lowest(soon, (entry) => entry.error) : lowest(quicker, (entry) => entry.wait);
  if (faster) badges.set(faster.model.id, "faster");

  const accurate = lowest(
    useful.filter((entry) => entry.error < best.error && entry.wait <= 10),
    (entry) => entry.error,
  );
  if (accurate && !badges.has(accurate.model.id)) badges.set(accurate.model.id, "accurate");
  return badges;
}

function quickest(among: readonly SpeechModel[]): SpeechModel | null {
  let best: SpeechModel | null = null;
  for (const model of among) if (best === null || model.seconds < best.seconds) best = model;
  return best;
}

/**
 * The downloaded model a dictation uses: the chosen one; otherwise a
 * suggested one, then the quickest that knows the wanted languages, then
 * the quickest there is.
 */
export function modelFor(
  chosen: string | null,
  models: readonly SpeechModel[],
  language: string | null,
  preferred: readonly string[],
): SpeechModel | null {
  const have = models.filter((model) => model.downloaded);
  if (have.length === 0) return null;
  const own = have.find((model) => model.id === chosen);
  if (own) return own;
  const badges = picks(models, language, preferred);
  for (const badge of BADGES) {
    const found = have.find((model) => badges.get(model.id) === badge);
    if (found) return found;
  }
  const wanted = wantedLanguages(language, preferred);
  return quickest(have.filter((model) => wanted.every((code) => knows(model, code)))) ?? quickest(have);
}

/** The model offered to someone who has none yet; `null` when none can be suggested. */
export function setupModel(
  models: readonly SpeechModel[],
  language: string | null,
  preferred: readonly string[],
): SpeechModel | null {
  const badges = picks(models, language, preferred);
  return models.find((model) => badges.get(model.id) === "recommended") ?? null;
}

/**
 * Every model, for the long list: the downloaded ones first, then the
 * suggested ones, then the rest from best to worst for the wanted languages
 * (the ones that were not measured for all of them last, by name).
 */
export function inOrder(
  models: readonly SpeechModel[],
  language: string | null,
  preferred: readonly string[],
): SpeechModel[] {
  const badges = picks(models, language, preferred);
  const wanted = wantedLanguages(language, preferred);
  const place = (model: SpeechModel) => {
    const badge = badges.get(model.id);
    return {
      model,
      downloaded: model.downloaded ? 0 : 1,
      badge: badge ? BADGES.indexOf(badge) : BADGES.length,
      cost: score(model, wanted)?.cost ?? null,
    };
  };
  return models
    .map(place)
    .sort((a, b) => {
      if (a.downloaded !== b.downloaded) return a.downloaded - b.downloaded;
      if (a.badge !== b.badge) return a.badge - b.badge;
      if ((a.cost === null) !== (b.cost === null)) return a.cost === null ? 1 : -1;
      if (a.cost !== null && b.cost !== null && a.cost !== b.cost) return a.cost - b.cost;
      return a.model.name.localeCompare(b.model.name, "en");
    })
    .map((entry) => entry.model);
}

/** Whether a model's name or description has what was typed, in any case. */
export function matches(model: SpeechModel, search: string): boolean {
  const typed = search.trim().toLowerCase();
  return typed === "" || model.name.toLowerCase().includes(typed) || model.about.toLowerCase().includes(typed);
}

/** Languages in a sentence: `English`, `English and Swedish`, `English, Swedish and German`. */
export function languageList(codes: readonly string[]): string {
  const names = codes.map((code) => languageName(code));
  if (names.length <= 1) return names[0] ?? "";
  return `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
}

/** How well a model writes the wanted languages: `Words wrong: English 4 %, Swedish 13 %`. */
export function accuracyLine(model: SpeechModel, languages: readonly string[]): string {
  const parts = languages.map((code) => {
    const name = languageName(code);
    if (!knows(model, code)) return `does not know ${name}`;
    const figure = measured(model, code);
    return figure === null ? `${name} not measured` : `${name} ${Math.round(figure)} %`;
  });
  return `Words wrong: ${parts.join(", ")}`;
}

/** How long a model takes: `30 seconds of speech take about 2 seconds`. */
export function speedLine(model: SpeechModel): string {
  const seconds = Math.max(0, model.seconds);
  return `30 seconds of speech take about ${seconds < 2 ? seconds.toFixed(1) : String(Math.round(seconds))} seconds`;
}

/** A size for reading: `190 MB`, `1.2 GB`. */
export function megabytes(bytes: number): string {
  const size = Math.max(0, bytes);
  if (size >= 1e9) return `${(size / 1e9).toFixed(1)} GB`;
  return `${Math.round(size / 1e6)} MB`;
}

// ───────────────────────── the words, into the message ─────────────────────────

/** Marks that sit against the word before them. */
const CLOSING = ".,;:!?)";

/**
 * Put dictated words into a text where the caret is. They get a space on
 * either side where they would otherwise run into what is there; the caret
 * ends just after them.
 */
export function insertWords(text: string, caret: number, words: string): { text: string; caret: number } {
  const at = Math.max(0, Math.min(Math.trunc(caret), text.length));
  const said = words.trim();
  if (said === "") return { text, caret: at };
  const before = text.slice(0, at);
  const after = text.slice(at);
  const lead = before !== "" && !/\s$/.test(before) ? " " : "";
  const next = after.charAt(0);
  const trail = next !== "" && !/\s/.test(next) && !CLOSING.includes(next) ? " " : "";
  const upTo = before + lead + said;
  return { text: upTo + trail + after, caret: upTo.length };
}

/** Put dictated words after everything that is in a text. */
export function appendWords(text: string, words: string): string {
  return insertWords(text, text.length, words).text;
}

// ───────────────────────── the sound ─────────────────────────

/** What speech models want: this many samples a second, one channel. */
export const RATE = 16_000;

/**
 * Sound as the microphone gives it, made into 16 kHz and 16-bit. Each
 * sample that comes out is the average of the ones that fall into it.
 */
export function downsample(input: Float32Array, fromRate: number): Int16Array {
  const whole = (value: number) => {
    const held = Math.max(-1, Math.min(1, value));
    return Math.round(held < 0 ? held * 32768 : held * 32767);
  };
  if (fromRate === RATE || !(fromRate > 0)) return Int16Array.from(input, whole);
  const ratio = fromRate / RATE;
  const output = new Int16Array(Math.floor(input.length / ratio));
  for (let index = 0; index < output.length; index += 1) {
    const from = Math.floor(index * ratio);
    // At least one sample each, also when the microphone is the slower one.
    const to = Math.min(input.length, Math.max(from + 1, Math.floor((index + 1) * ratio)));
    let sum = 0;
    for (let at = from; at < to; at += 1) sum += input[at]!;
    output[index] = whole(sum / (to - from));
  }
  return output;
}

/**
 * How loud a piece of sound is, 0 to 1, for the meter. Speech at a normal
 * distance lands around the middle; quiet speech still shows.
 */
export function level(chunk: Float32Array): number {
  if (chunk.length === 0) return 0;
  let squares = 0;
  for (const sample of chunk) squares += sample * sample;
  const loudness = Math.sqrt(squares / chunk.length);
  return Math.max(0, Math.min(1, Math.sqrt(loudness * 2.5)));
}

/** The samples as text for the way to the speech helper: low byte first. */
export function toBase64(samples: Int16Array): string {
  const bytes = new Uint8Array(samples.length * 2);
  const view = new DataView(bytes.buffer);
  for (let index = 0; index < samples.length; index += 1) view.setInt16(index * 2, samples[index]!, true);
  // A piece at a time (each a whole number of threes, so the pieces join up):
  // minutes of sound are too many arguments for one call.
  const PIECE = 3 * 8192;
  let out = "";
  for (let at = 0; at < bytes.length; at += PIECE) {
    out += btoa(String.fromCharCode(...bytes.subarray(at, at + PIECE)));
  }
  return out;
}

// ───────────────────────── time ─────────────────────────

/** A dictation stops by itself after this long. */
export const MOST_MS = 5 * 60 * 1000;

/** How long it has been listening: `0:07`, `1:23`. */
export function clock(ms: number): string {
  const seconds = Math.max(0, Math.floor(ms / 1000));
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}

// ───────────────────────── the words beside the message box ─────────────────────────

/**
 * What the microphone button says (its tooltip and to a screen reader).
 * `keyHints`: keyboard shortcuts are named (`useKeyHints`: not on a phone,
 * nor in the phone layout).
 */
export function micLabel(listening: boolean, keyHints: boolean): string {
  const words = listening ? "Stop and write it down" : "Dictate";
  return keyHints ? `${words} (Ctrl+M)` : words;
}

/** What "Throw away" on the dictation strip says when hovered. */
export function throwAwayLabel(keyHints: boolean): string {
  return keyHints ? "Throw away (Esc)" : "Throw away";
}

/** What the language switch beside the microphone says; on a phone it is tapped, not clicked. */
export function languageSwitchLabel(language: string, phone: boolean): string {
  return `Dictation language: ${language} (${phone ? "tap" : "click"} to change)`;
}

// ───────────────────────── when the microphone does not start ─────────────────────────

/** What to say when the microphone could not be started on a phone, by the name of the failure. */
function phoneMicProblem(name: string): string {
  switch (name) {
    case "NotAllowedError":
    case "SecurityError":
      return onIos()
        ? "iOS is not letting Octet use the microphone. Open Settings → Octet → Microphone, and allow it."
        : "Android is not letting Octet use the microphone. Open Android's Settings → Apps → Octet → Permissions → Microphone, and allow it.";
    case "NotFoundError":
    case "OverconstrainedError":
      return "Octet found no microphone on this phone.";
    case "NotReadableError":
    case "AbortError":
      return "The microphone is not answering. Another app may be using it.";
    default:
      return "Octet could not start the microphone.";
  }
}

/** What to say when the microphone could not be started, by the name of the failure (`phone`: in the phone app). */
export function micProblem(name: string, phone = false): string {
  if (phone) return phoneMicProblem(name);
  switch (name) {
    case "NotAllowedError":
    case "SecurityError":
      return 'Windows is not letting Octet use the microphone. Open Windows Settings → Privacy & security → Microphone, and switch on "Let desktop apps access your microphone".';
    case "NotFoundError":
    case "OverconstrainedError":
      return "Octet found no microphone. Plug one in, or choose another under Settings → Voice.";
    case "NotReadableError":
    case "AbortError":
      return "The microphone is not answering. Another program may be using it.";
    default:
      return "Octet could not start the microphone.";
  }
}

// ───────────────────────── the steps of a dictation ─────────────────────────

/**
 * Where a dictation is. `key`: the message box it was started in (or
 * `TRY_KEY`). Every
 * dictation gets a `ticket` of its own, so that something arriving late for
 * one that was thrown away can be told apart and dropped.
 */
export type Dictation =
  | { phase: "idle" }
  | { phase: "starting"; ticket: number; key: string }
  | { phase: "listening"; ticket: number; key: string; since: number }
  | { phase: "transcribing"; ticket: number; key: string };

export const IDLE: Dictation = { phase: "idle" };

/**
 * The key of a dictation started from "Try it" in Settings → Voice: what is
 * heard is shown there and goes into no message box. No thread has this id.
 */
export const TRY_KEY = "settings:try";

/** What can happen to a dictation. All but `start` and `discard` name the dictation they are about. */
export type DictationStep =
  /** The microphone was pressed. */
  | { type: "start"; ticket: number; key: string }
  /** The microphone is on. */
  | { type: "heard"; ticket: number; at: number }
  /** The microphone could not be started. */
  | { type: "failed"; ticket: number }
  /** Enough said: write it down. */
  | { type: "stop"; ticket: number }
  /** The text, or the reason there is none, has arrived. */
  | { type: "answer"; ticket: number }
  /** Thrown away. */
  | { type: "discard" };

/** Whether this ticket is the dictation that is under way. */
export function isCurrent(now: Dictation, ticket: number): boolean {
  return now.phase !== "idle" && now.ticket === ticket;
}

/**
 * The dictation after something happened. A step for another dictation than
 * the one under way, or one that does not fit where it is, changes nothing:
 * the very same value comes back.
 */
export function advance(now: Dictation, step: DictationStep): Dictation {
  if (step.type === "discard") return now.phase === "idle" ? now : IDLE;
  if (step.type === "start") {
    return now.phase === "idle" ? { phase: "starting", ticket: step.ticket, key: step.key } : now;
  }
  if (!isCurrent(now, step.ticket) || now.phase === "idle") return now;
  switch (step.type) {
    case "heard":
      return now.phase === "starting"
        ? { phase: "listening", ticket: now.ticket, key: now.key, since: step.at }
        : now;
    case "failed":
      return now.phase === "starting" ? IDLE : now;
    case "stop":
      return now.phase === "listening" ? { phase: "transcribing", ticket: now.ticket, key: now.key } : now;
    case "answer":
      return now.phase === "transcribing" ? IDLE : now;
  }
}
