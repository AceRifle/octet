// Dictation: press the microphone, speak, press again, and the words are in
// the message box. Kept here, outside the screens, so that a dictation goes
// on when the message box is swapped for another thread's.
//
// Dictation is off until the person chooses where their speech is turned
// into text (`Where`): on this computer, or at a service on the internet
// with one of their own API keys. The sound lives in memory from the
// microphone to that place and is gone after that. The words go into the
// message box and nowhere else, and nothing here sends a message.
//
// On a phone "this computer" is the computer that stands in (`lib/phone.ts`):
// the recording goes to it through Connect and is written down there, with
// its speech model or a service and one of its API-key accounts.

import { backend } from "./bridge";
import { noSpeechModelOn, onPhone } from "./phone";
import type { Microphone, Recording } from "./recorder";
import {
  can,
  changeSettings,
  chooseVoiceLanguages,
  cleanupDictation,
  getState,
  NEW_THREAD,
  openSettings,
  remember,
  remembered,
  setVoiceState,
  standInName,
  toast,
  whenForgotten,
} from "./store";
import type { CloudSpeechModel, SpeechModel, Voice } from "./types";
import { boxes, deleteUnsent, setUnsent, unsent } from "./unsent";
import {
  advance,
  appendWords,
  dictationLanguage,
  fitting,
  isCurrent,
  languageAfter,
  LANGUAGES_KEY,
  micProblem,
  modelFor,
  MOST_MS,
  serviceName,
  toBase64,
  TRY_KEY,
  WHERE_KEY,
  type DictationStep,
  type Where,
} from "./voice";

// ───────────────────────── what is typed but not sent ─────────────────────────

// (Kept in `unsent.ts`, where the store puts text in too.)
export { boxes, unsent };
// A deleted thread's text goes with it.
whenForgotten((threads) => {
  for (const thread of threads) {
    deleteUnsent(thread);
    clearDictationCleanup(thread);
  }
});

/** The message box on screen, and how words are put in at its cursor. */
let onScreen: { key: string; write: (words: string) => void } | null = null;

/**
 * A message box is on screen: dictated words for it go in at its cursor.
 * Returns what to call when it leaves the screen.
 */
export function showBox(key: string, write: (words: string) => void): () => void {
  const box = { key, write };
  onScreen = box;
  return () => {
    if (onScreen === box) onScreen = null;
  };
}

/** The thread whose message box the screen shows, or would show. */
export function boxOnScreen(): string {
  return getState().selected ?? NEW_THREAD;
}

function writeDown(key: string, words: string): void {
  // Tried in Settings → Voice: shown there, and put into no message.
  if (key === TRY_KEY) return setVoiceState({ tried: words });
  if (onScreen?.key === key) return onScreen.write(words);
  setUnsent(key, appendWords(unsent.get(key) ?? "", words));
  for (const tell of boxes) tell(key);
  if (key !== boxOnScreen()) {
    toast("info", "What you dictated was added to the message you were writing in the other thread.");
  }
}

// ───────────────────────── the dictation itself ─────────────────────────

/** The microphone to use (a device id); absent: the computer's own choice. */
const MICROPHONE = "octet.voice.microphone";

/** What turns the recording of a dictation into text: a speech model on this computer, or a service. */
type Writer = { kind: "computer"; model: string } | Extract<Where, { kind: "cloud" }>;

let tickets = 0;
/** The microphone, while it is on. */
let recording: Recording | null = null;
/** What the dictation under way will be written down with. */
let using: Writer | null = null;
/** Ends a dictation that goes on too long. */
let timer: ReturnType<typeof setTimeout> | undefined;
/** The message box a dictation was asked for in, while "Set up dictation" is in the way. */
let waiting: string | null = null;

/** How long a failed recording's audio buffer stays retryable in memory (2 minutes). */
export const FAILED_AUDIO_TTL_MS = 2 * 60 * 1000;

export interface FailedTranscription {
  key: string;
  model: Writer;
  audio: string;
  language: string | null;
  words: string[];
  expiresAt: number;
}

/** Last failed recording kept briefly in memory for one-click Retry. */
let lastFailed: FailedTranscription | null = null;
let failedClearTimer: ReturnType<typeof setTimeout> | undefined;

/** Pure helper: whether a failed transcription record is still within its TTL and matches `key`. */
export function isRetryableFailure(
  failed: Pick<FailedTranscription, "key" | "expiresAt"> | null,
  key: string,
  now = Date.now(),
): boolean {
  return failed !== null && failed.key === key && now < failed.expiresAt;
}

export interface DictationCleanupUndo {
  key: string;
  raw: string;
  cleaned: string;
}

/**
 * Pure helper: revert the last occurrence of `undo.cleaned` inside `text` back
 * to `undo.raw`. Returns `null` if `undo.cleaned` is no longer present.
 */
export function undoCleanedWords(
  text: string,
  undo: Pick<DictationCleanupUndo, "raw" | "cleaned">,
): string | null {
  if (undo.cleaned === "") return null;
  const idx = text.lastIndexOf(undo.cleaned);
  if (idx === -1) return null;
  return text.slice(0, idx) + undo.raw + text.slice(idx + undo.cleaned.length);
}

/** Clear the lightweight "Dictation tidied" undo chip from memory (all keys or one key). */
export function clearDictationCleanup(key?: string): void {
  const currentCleanup = getState().voice.lastCleanup;
  if (currentCleanup === null) return;
  if (key !== undefined && currentCleanup.key !== key) return;
  setVoiceState({ lastCleanup: null });
}

/** Clear any cached failed recording from memory and UI state. */
export function clearFailedDictation(): void {
  clearTimeout(failedClearTimer);
  failedClearTimer = undefined;
  lastFailed = null;
  if (getState().voice.failedDictation !== null) {
    setVoiceState({ failedDictation: null });
  }
}

function rememberFailed(entry: FailedTranscription, message: string): void {
  clearTimeout(failedClearTimer);
  lastFailed = entry;
  setVoiceState({ failedDictation: { key: entry.key, message } });
  failedClearTimer = setTimeout(() => {
    if (lastFailed === entry) clearFailedDictation();
  }, Math.max(0, entry.expiresAt - Date.now()));
}

function messageOf(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

function voice(): Voice {
  return getState().settings?.voice ?? { words: [] };
}

function step(change: DictationStep): void {
  const now = getState().voice.dictation;
  const next = advance(now, change);
  if (next !== now) setVoiceState(next.phase === "listening" ? { dictation: next } : { dictation: next, level: 0 });
}

function current(ticket: number): boolean {
  return isCurrent(getState().voice.dictation, ticket);
}

/** The microphone button: start, or stop and write down. */
export function toggleDictation(key: string): void {
  const phase = getState().voice.dictation.phase;
  if (phase === "idle") void begin(key);
  else if (phase === "listening") void finish();
}

/** Stop recording and transcribe immediately (used when pressing Enter while recording). */
export function finishDictationNow(): boolean {
  if (getState().voice.dictation.phase !== "listening") return false;
  void finish();
  return true;
}

/**
 * Optionally run the small-model grammar/spelling cleanup pass when opted in,
 * honoring the ticket rule so cancelled dictations never land, and always
 * falling back to raw words on error/unsupported engine.
 */
async function deliverTranscribed(
  ticket: number,
  key: string,
  rawText: string,
  customWords: readonly string[],
): Promise<void> {
  const raw = rawText.trim();
  if (raw === "") {
    if (!current(ticket)) return;
    step({ type: "answer", ticket });
    if (key !== TRY_KEY) toast("info", "Octet heard no words.");
    else writeDown(key, "");
    return;
  }
  const nowState = getState();
  const thread = key === NEW_THREAD || key === TRY_KEY ? null : key;
  const targetMachine = thread !== null ? (nowState.home[thread] ?? null) : null;
  const shouldClean =
    nowState.settings?.voice_cleanup === true &&
    (can(nowState, "voice_cleanup", targetMachine) || can(nowState, "voice_cleanup"));
  let finalWords = raw;
  if (shouldClean) {
    try {
      const cleaned = (await cleanupDictation(raw, thread, customWords)).trim();
      if (cleaned !== "") finalWords = cleaned;
    } catch {
      finalWords = raw;
    }
  }
  if (!current(ticket)) return;
  step({ type: "answer", ticket });
  if (key !== TRY_KEY) {
    if (finalWords !== raw) setVoiceState({ lastCleanup: { key, raw, cleaned: finalWords } });
    else clearDictationCleanup(key);
  }
  writeDown(key, finalWords);
}

/** Retry transcribing the last failed recording kept in memory. */
export async function retryFailedDictation(key: string): Promise<void> {
  if (getState().voice.dictation.phase !== "idle") return;
  const cached = lastFailed;
  if (!isRetryableFailure(cached, key) || cached === null) {
    clearFailedDictation();
    return;
  }
  const ticket = ++tickets;
  clearFailedDictation();
  step({ type: "start", ticket, key: cached.key });
  step({ type: "heard", ticket, at: Date.now() });
  step({ type: "stop", ticket });
  try {
    const api = await backend();
    const text =
      cached.model.kind === "computer"
        ? await api.voiceTranscribe(cached.model.model, cached.language, cached.words, cached.audio)
        : await api.voiceTranscribeCloud(
            cached.model.provider,
            cached.model.account,
            cached.model.model,
            cached.language,
            cached.words,
            cached.audio,
          );
    if (!current(ticket)) return;
    await deliverTranscribed(ticket, cached.key, text, cached.words);
  } catch (err) {
    if (!current(ticket)) return;
    step({ type: "answer", ticket });
    const msg = messageOf(err);
    if (msg !== "Stopped.") {
      rememberFailed({ ...cached, expiresAt: Date.now() + FAILED_AUDIO_TTL_MS }, msg);
      toast("error", msg);
    }
  }
}

/**
 * What a dictation started now would be written down with. `null`: it
 * cannot start, and the person was shown where to put that right.
 */
async function writer(key: string): Promise<Writer | null> {
  const where = getState().voice.where;
  // Off: choosing a place comes first. Nothing is recorded.
  if (where.kind === "off") {
    openSettings("voice");
    return null;
  }
  if (where.kind === "cloud") {
    const still = fitting(getState().accounts, where.provider).some((account) => account.id === where.account);
    if (still && (where.provider !== "openrouter" || where.model !== null)) return where;
    openSettings("voice");
    // On a phone the accounts are those of the computer that stands in, which may be another one now.
    const name = standInName(getState());
    toast(
      "info",
      typeof name === "string"
        ? `${name} does not have the API key you chose for ${serviceName(where.provider)}. Choose again where your speech is turned into text.`
        : "Choose again where your speech is turned into text.",
    );
    return null;
  }
  try {
    // On a phone the list is that computer's, and a model may have been downloaded there meanwhile.
    if (getState().voice.models === null || onPhone()) await loadSpeechModels();
  } catch (err) {
    toast("error", messageOf(err));
    return null;
  }
  const said = voice();
  const spoken = getState().voice.spoken;
  const language = dictationLanguage(said.language ?? null, spoken);
  const model = modelFor(said.model ?? null, getState().voice.models ?? [], language, spoken);
  if (model === null && onPhone()) {
    // Models are downloaded at the computer itself, not from the phone.
    openSettings("voice");
    toast("error", noSpeechModelOn(standInName(getState()) ?? "The computer"));
    return null;
  }
  if (model === null) {
    // Something else was started while the list was fetched: that one is not interrupted.
    if (getState().voice.dictation.phase !== "idle") return null;
    waiting = key;
    setVoiceState({ settingUp: true });
    return null;
  }
  return { kind: "computer", model: model.id };
}

async function begin(key: string): Promise<void> {
  const model = await writer(key);
  // Nothing to write it down with yet, or something else was started while the list was fetched.
  if (model === null || getState().voice.dictation.phase !== "idle") return;

  clearFailedDictation();
  clearDictationCleanup(key);
  const ticket = ++tickets;
  if (key === TRY_KEY) setVoiceState({ tried: null });
  step({ type: "start", ticket, key });
  if (!current(ticket)) return;
  let started: Recording;
  try {
    const api = await backend();
    started = await api.record(chosenMicrophone(), (level) => {
      if (getState().voice.dictation.phase === "listening" && current(ticket)) setVoiceState({ level });
    });
  } catch (err) {
    if (!current(ticket)) return;
    step({ type: "failed", ticket });
    const name = typeof err === "object" && err !== null && "name" in err ? String(err.name) : "";
    toast("error", micProblem(name, onPhone()));
    return;
  }
  // Thrown away before the microphone was on.
  if (!current(ticket)) return started.cancel();
  recording = started;
  using = model;
  step({ type: "heard", ticket, at: Date.now() });
  timer = setTimeout(() => {
    if (!current(ticket)) return;
    toast("info", "Dictation stops after five minutes. Here is what you said so far.");
    void finish();
  }, MOST_MS);
}

async function finish(): Promise<void> {
  const now = getState().voice.dictation;
  const taken = recording;
  const model = using;
  if (now.phase !== "listening" || taken === null || model === null) return;
  const { ticket, key } = now;
  clearTimeout(timer);
  recording = null;
  step({ type: "stop", ticket });

  let text: string;
  let capturedAudio: string | null = null;
  let capturedLanguage: string | null = null;
  let capturedWords: string[] = [];
  try {
    const samples = await taken.stop();
    if (!current(ticket)) return;
    const api = await backend();
    const said = voice();
    capturedLanguage = dictationLanguage(said.language ?? null, getState().voice.spoken);
    capturedWords = [...said.words];
    capturedAudio = toBase64(samples);
    text =
      model.kind === "computer"
        ? await api.voiceTranscribe(model.model, capturedLanguage, capturedWords, capturedAudio)
        : await api.voiceTranscribeCloud(
            model.provider,
            model.account,
            model.model,
            capturedLanguage,
            capturedWords,
            capturedAudio,
          );
  } catch (err) {
    if (!current(ticket)) return;
    step({ type: "answer", ticket });
    const msg = messageOf(err);
    // `Stopped.`: it was thrown away; there is nothing to say.
    if (msg !== "Stopped.") {
      if (capturedAudio !== null && capturedAudio.length > 0) {
        rememberFailed(
          {
            key,
            model,
            audio: capturedAudio,
            language: capturedLanguage,
            words: capturedWords,
            expiresAt: Date.now() + FAILED_AUDIO_TTL_MS,
          },
          msg,
        );
      }
      toast("error", msg);
    }
    return;
  }
  // Thrown away meanwhile: the answer is nobody's.
  if (!current(ticket)) return;
  await deliverTranscribed(ticket, key, text, capturedWords);
}

/** Throw the dictation away: nothing is written down. */
export function cancelDictation(): void {
  const now = getState().voice.dictation;
  if (now.phase === "idle") return;
  clearTimeout(timer);
  recording?.cancel();
  recording = null;
  if (now.phase === "transcribing") {
    void backend()
      .then((api) => api.voiceStop())
      .catch(() => undefined);
  }
  step({ type: "discard" });
}

/**
 * The app went to the background. On a phone, a dictation that is listening
 * is thrown away: the microphone goes off and nothing is written down. (What
 * is already being written down goes on and lands as usual; and while it is
 * starting, Android's question about the microphone may be what hid the page.)
 */
export function dictationHidden(): void {
  if (!onPhone()) return;
  if (getState().voice.dictation.phase === "listening") cancelDictation();
}

/** "Try it" in Settings → Voice is left: what was being tried ends, and what was heard is forgotten. */
export function endTry(): void {
  const now = getState().voice.dictation;
  if (now.phase !== "idle" && now.key === TRY_KEY) cancelDictation();
  // What was waiting on "Set up dictation" for it is forgotten with it.
  if (waiting === TRY_KEY) waiting = null;
  if (getState().voice.tried !== null) setVoiceState({ tried: null });
}

// ───────────────────────── where, and which microphone ─────────────────────────

/**
 * Choose where speech is turned into text (or switch dictation off). A
 * dictation that is under way is thrown away: it was started for the place
 * that was chosen before.
 */
export function setWhere(where: Where): void {
  cancelDictation();
  remember(WHERE_KEY, JSON.stringify(where));
  setVoiceState({ where });
}

/**
 * Say which languages you speak (never none). A language that was fixed
 * beside the microphone is let go of when one was added, or when it is no
 * longer among them (`languageAfter`).
 */
export function setSpoken(spoken: string[]): void {
  if (spoken.length === 0) return;
  const before = getState().voice.spoken;
  remember(LANGUAGES_KEY, spoken);
  setVoiceState({ spoken });
  chooseVoiceLanguages(spoken);
  const chosen = voice().language ?? null;
  if (languageAfter(chosen, before, spoken) !== chosen) setVoice({ language: null });
}

/** The microphone that was chosen (a device id), or `null` for the computer's own choice. */
export function chosenMicrophone(): string | null {
  const id = remembered(MICROPHONE);
  return id === null || id === "" ? null : id;
}

/** Choose the microphone dictation uses; `null`: the computer's own choice. */
export function chooseMicrophone(id: string | null): void {
  if (id !== null) return remember(MICROPHONE, id);
  try {
    localStorage.removeItem(MICROPHONE);
  } catch {
    // Nothing was kept, so there is nothing to forget.
  }
}

/** The microphones of this computer, for choosing one. Empty when they cannot be listed. */
export async function listMicrophones(): Promise<Microphone[]> {
  try {
    const api = await backend();
    return await api.microphones();
  } catch {
    return [];
  }
}

export function closeVoiceSetup(): void {
  waiting = null;
  setVoiceState({ settingUp: false });
}

/** "Start dictating" in "Set up dictation": the dialog goes, and the message box the microphone was pressed in listens. */
export function startAfterSetup(): void {
  const key = waiting ?? boxOnScreen();
  closeVoiceSetup();
  void begin(key);
}

// ───────────────────────── speech models and how dictation is set up ─────────────────────────

/** The speech models OpenRouter offers, for choosing one. Rejects with a sentence. */
export async function cloudSpeechModels(): Promise<CloudSpeechModel[]> {
  const api = await backend();
  return api.voiceCloudModels();
}

/** Fetch the list of speech models. Rejects with a sentence. */
export async function loadSpeechModels(): Promise<SpeechModel[]> {
  const api = await backend();
  const models = await api.voiceModels();
  setVoiceState({ models });
  return models;
}

let hearing = false;

/**
 * Download a speech model. Resolves with `null` when it is there (or was
 * stopped), and with a sentence when it did not work.
 */
export async function downloadSpeechModel(id: string): Promise<string | null> {
  if (getState().voice.download !== null) return "Another speech model is being downloaded. Wait for it to finish.";
  const model = getState().voice.models?.find((entry) => entry.id === id);
  setVoiceState({ download: { id, have: model?.partly ?? 0, of: model?.bytes ?? 0 } });
  try {
    const api = await backend();
    if (!hearing) {
      hearing = true;
      await api.onVoiceDownload((progress) => {
        if (getState().voice.download?.id === progress.id) setVoiceState({ download: progress });
      });
    }
    await api.voiceDownload(id);
    return null;
  } catch (err) {
    return messageOf(err);
  } finally {
    setVoiceState({ download: null });
    await loadSpeechModels().catch(() => undefined);
  }
}

export function cancelSpeechDownload(): void {
  void backend()
    .then((api) => api.voiceCancelDownload())
    .catch(() => undefined);
}

export async function removeSpeechModel(id: string): Promise<void> {
  try {
    const api = await backend();
    await api.voiceRemove(id);
  } catch (err) {
    toast("error", messageOf(err));
  }
  await loadSpeechModels().catch(() => undefined);
}

/** Change how dictation is set up (the model, the language, the person's own words). */
export function setVoice(patch: Partial<Voice>): void {
  changeSettings({ voice: { ...voice(), ...patch } });
}
