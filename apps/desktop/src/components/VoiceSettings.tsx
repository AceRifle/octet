// Settings → Voice: where speech is turned into text (off until chosen),
// the language of dictation, the speech models of this computer, the
// person's own words, the microphone, and a place to try it. What is tried
// here is a dictation like any other (`lib/dictation.ts`), except that the
// words are shown on this page instead of going into a message.
//
// On a phone the computer that stands in turns speech into text (its speech
// model, or a service with one of its API keys): the page names it, lists
// its speech models without the buttons that download and remove them (that
// is done at the computer), and offers no choice of microphone.

import { useEffect, useId, useRef, useState } from "react";

import {
  cloudSpeechModels,
  downloadSpeechModel,
  endTry,
  loadSpeechModels,
  removeSpeechModel,
  setSpoken,
  setVoice,
  setWhere,
  toggleDictation,
} from "../lib/dictation";
import { API_KEYS_ON_A_COMPUTER, dictationGoesTo, speechModelsOn } from "../lib/phone";
import { can, changeSettings, openSettings, standInName, useStore } from "../lib/store";
import type { CloudSpeechModel, SpeechModel } from "../lib/types";
import {
  BADGES,
  dictationLanguage,
  fitting,
  inOrder,
  languageList,
  languageName,
  LANGUAGES,
  matches,
  modelFor,
  MOST_LANGUAGES,
  picks,
  serviceName,
  SERVICES,
  TRY_KEY,
  wantedLanguages,
  wordsFrom,
  type Badge,
  type CloudProvider,
  type Where,
} from "../lib/voice";
import { DictationStrip } from "./Composer";
import { Button, Icon, Spinner, Switch } from "./ui";
import { MicrophonePicker, ModelCard, useMicrophones } from "./VoiceDialogs";
import { Row, RowText, SettingBox } from "./SettingRow";
import { SectionTitle } from "./SettingsSearch";
import { VOICE } from "../lib/settingstexts";

// ───────────────────────── where speech is turned into text ─────────────────────────

type Cloud = Extract<Where, { kind: "cloud" }>;

/**
 * What happens to a recording at a service, said before it is chosen and while it is in use.
 * `computer`: on a phone, the computer that sends it there (the one that stands in).
 */
function whatIsSent(provider: CloudProvider, computer?: string): string {
  const name = serviceName(provider);
  const sender = computer ?? "Octet";
  return provider === "openrouter"
    ? `After you stop talking, ${sender} sends the recording to OpenRouter, which chooses who runs the model you picked and bills your API key. Octet asks that nothing is kept; the settings of your OpenRouter account may allow more.`
    : `After you stop talking, ${sender} sends the recording and your own words to ${name}. ${name} bills the API key of this account.`;
}

/**
 * On a phone, the name of the computer that turns speech into text (the one
 * that stands in); `undefined` on a computer.
 */
function usePhoneComputer(): string | undefined {
  const name = useStore(standInName);
  return name === undefined ? undefined : (name ?? "the computer");
}

/** OpenRouter's speech models, fetched when they are wanted. */
function useCloudModels(wanted: boolean) {
  const [models, setModels] = useState<CloudSpeechModel[] | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [tries, setTries] = useState(0);
  useEffect(() => {
    if (!wanted) return;
    let here = true;
    setModels(null);
    setProblem(null);
    cloudSpeechModels().then(
      (found) => here && setModels(found),
      (err: unknown) => here && setProblem(err instanceof Error ? err.message : String(err)),
    );
    return () => {
      here = false;
    };
  }, [wanted, tries]);
  return { models, problem, again: () => setTries((count) => count + 1) };
}

/**
 * A service on the internet: which of the person's API keys pays, and for
 * OpenRouter which model. `saved`: the service is in use, and a change is
 * kept at once; otherwise nothing is kept before "Use ‹name›".
 */
function Service({ provider, saved, onDone }: { provider: CloudProvider; saved: Cloud | null; onDone: () => void }) {
  const accounts = fitting(
    useStore((state) => state.accounts),
    provider,
  );
  const [pickedAccount, setPickedAccount] = useState<string | null>(null);
  const [pickedModel, setPickedModel] = useState<string | null>(null);
  const id = useId();
  const name = serviceName(provider);
  const needsModel = provider === "openrouter";
  const listed = useCloudModels(needsModel && accounts.length > 0);
  const computer = usePhoneComputer();

  if (accounts.length === 0 && computer !== undefined) {
    // A phone adds no API key: that is done on a computer.
    return (
      <div className="voice-service">
        <p>
          {computer} has no API key for {name} yet. {API_KEYS_ON_A_COMPUTER}
        </p>
      </div>
    );
  }
  if (accounts.length === 0) {
    return (
      <div className="voice-service">
        <p>Octet has no API key for {name} yet.</p>
        <div className="voice-service-buttons">
          <Button icon="plus" onClick={() => openSettings("accounts")}>
            Add an API key
          </Button>
        </div>
      </div>
    );
  }

  // In use: what is saved. Being chosen: what was picked here, or the only account there is.
  const wantedAccount = saved ? saved.account : (pickedAccount ?? accounts[0]!.id);
  const account = accounts.find((entry) => entry.id === wantedAccount) ?? null;
  const model = saved ? saved.model : pickedModel;
  const choose = (change: { account?: string; model?: string | null }) => {
    if (saved) return setWhere({ ...saved, ...change });
    if (change.account !== undefined) setPickedAccount(change.account);
    if (change.model !== undefined) setPickedModel(change.model);
  };

  return (
    <div className="voice-service">
      {accounts.length > 1 || account === null ? (
        <div className="field">
          <label className="field-label" htmlFor={`${id}-account`}>
            API key
          </label>
          <select
            id={`${id}-account`}
            className="select"
            value={account?.id ?? ""}
            onChange={(event) => choose({ account: event.target.value })}
          >
            {account === null && (
              <option value="" disabled>
                Choose an API key…
              </option>
            )}
            {accounts.map((entry) => (
              <option key={entry.id} value={entry.id}>
                {entry.label}
              </option>
            ))}
          </select>
          {account === null && (
            <p className="dialog-problem" role="alert">
              The API key that was chosen is no longer in Octet. Choose another.
            </p>
          )}
        </div>
      ) : (
        <p>
          <span className="voice-heard-label">API key: </span>
          {account.label}
        </p>
      )}
      {needsModel && (
        <div className="field">
          <label className="field-label" htmlFor={`${id}-model`}>
            Model
          </label>
          {listed.problem !== null ? (
            <>
              <p className="dialog-problem" role="alert">
                {listed.problem}
              </p>
              <Button size="small" onClick={listed.again}>
                Try again
              </Button>
            </>
          ) : listed.models === null ? (
            <p className="starting">
              <Spinner /> Asking OpenRouter for its speech models…
            </p>
          ) : (
            <select
              id={`${id}-model`}
              className="select"
              value={model ?? ""}
              onChange={(event) => choose({ model: event.target.value === "" ? null : event.target.value })}
            >
              <option value="" disabled>
                Choose a model…
              </option>
              {listed.models.map((entry) => (
                <option key={entry.id} value={entry.id}>
                  {entry.name}
                </option>
              ))}
              {model !== null && !listed.models.some((entry) => entry.id === model) && (
                <option value={model}>{model}</option>
              )}
            </select>
          )}
        </div>
      )}
      <p className="field-note">{whatIsSent(provider, computer)}</p>
      {!saved && (
        <div className="voice-service-buttons">
          <Button
            kind="primary"
            disabled={account === null || (needsModel && model === null)}
            onClick={() => {
              if (account === null) return;
              setWhere({ kind: "cloud", provider, account: account.id, model: needsModel ? model : null });
              onDone();
            }}
          >
            Use {name}
          </Button>
          <Button onClick={onDone}>Cancel</Button>
        </div>
      )}
    </div>
  );
}

function TranscribeWith({ where }: { where: Where }) {
  /** A service that was picked in the list and is not in use yet. */
  const [pending, setPending] = useState<CloudProvider | null>(null);
  const saved = where.kind === "cloud" ? where : null;
  const shown = pending ?? saved?.provider ?? where.kind;

  const choose = (value: string) => {
    const service = SERVICES.find((entry) => entry.id === value);
    if (!service) {
      setPending(null);
      return setWhere(value === "computer" ? { kind: "computer" } : { kind: "off" });
    }
    setPending(saved?.provider === service.id ? null : service.id);
  };
  const computer = usePhoneComputer();

  return (
    <SettingBox text={VOICE.transcribeWith} className="setting-tall">
      <div className="setting-tall-head">
        <RowText text={VOICE.transcribeWith} about={computer === undefined ? undefined : dictationGoesTo(computer)} />
        <select
          className="select"
          aria-label={VOICE.transcribeWith.title}
          value={shown}
          onChange={(event) => choose(event.target.value)}
        >
          <option value="off">Off</option>
          {/* On a phone the option names the computer ("On Server"), which reads oddly under "On a device". */}
          <optgroup label={computer === undefined ? "On a device" : "With its own speech model"}>
            <option value="computer">{computer === undefined ? "This computer" : `On ${computer}`}</option>
          </optgroup>
          <optgroup
            label={
              computer === undefined
                ? "A cloud service, with your own API key"
                : `A cloud service, with an API key of ${computer}`
            }
          >
            {SERVICES.map((service) => (
              <option key={service.id} value={service.id}>
                {service.name}
              </option>
            ))}
          </optgroup>
        </select>
      </div>
      {pending !== null ? (
        <Service key={pending} provider={pending} saved={null} onDone={() => setPending(null)} />
      ) : (
        saved && <Service key={saved.provider} provider={saved.provider} saved={saved} onDone={() => undefined} />
      )}
    </SettingBox>
  );
}

// ───────────────────────── language and speech models ─────────────────────────

/** The languages the person speaks: one chip each, and a list to add another from. */
function Spoken({ spoken }: { spoken: readonly string[] }) {
  const more = LANGUAGES.filter((entry) => !spoken.includes(entry.code));
  return (
    <SettingBox text={VOICE.languages} className="setting-tall">
      <RowText text={VOICE.languages} />
      <div className="voice-languages">
        <ul className="voice-language-list" aria-label="Languages you speak">
          {spoken.map((code) => (
            <li key={code} className="voice-language">
              {languageName(code)}
              <button
                type="button"
                className="icon-button voice-language-remove"
                aria-label={`Remove ${languageName(code)}`}
                title={spoken.length === 1 ? "Octet needs at least one language." : `Remove ${languageName(code)}`}
                disabled={spoken.length === 1}
                onClick={() => setSpoken(spoken.filter((entry) => entry !== code))}
              >
                <Icon name="x" size={12} />
              </button>
            </li>
          ))}
        </ul>
        {spoken.length < MOST_LANGUAGES && more.length > 0 && (
          <select
            className="select"
            aria-label="Add a language"
            value=""
            onChange={(event) => {
              if (event.target.value !== "") setSpoken([...spoken, event.target.value]);
            }}
          >
            <option value="">Add a language…</option>
            {more.map((entry) => (
              <option key={entry.code} value={entry.code}>
                {entry.name}
              </option>
            ))}
          </select>
        )}
      </div>
    </SettingBox>
  );
}

const BADGE_WORDS: Record<Badge, string> = {
  recommended: "Recommended",
  faster: "Faster",
  accurate: "More accurate",
};

function Models({
  language,
  preferred,
  chosen,
}: {
  /** The language a dictation is in; `null`: worked out each time. */
  language: string | null;
  /** The languages the person speaks. */
  preferred: readonly string[];
  /** The speech model that was chosen, if one was. */
  chosen: string | null;
}) {
  const models = useStore((state) => state.voice.models);
  const download = useStore((state) => state.voice.download);
  /** On a phone: the computer whose models these are (they are downloaded and removed there). */
  const computer = usePhoneComputer();
  /** Why the list could not be fetched. */
  const [missing, setMissing] = useState<string | null>(null);
  /** The download that did not work, and why. */
  const [problem, setProblem] = useState<{ id: string; text: string } | null>(null);
  /** The long list is open, and what was typed to search it. */
  const [all, setAll] = useState(false);
  const [search, setSearch] = useState("");

  // Asked for afresh each time the page is opened: a model may have come or gone.
  useEffect(() => {
    loadSpeechModels().then(
      () => setMissing(null),
      (err: unknown) => setMissing(err instanceof Error ? err.message : String(err)),
    );
  }, []);

  const wanted = wantedLanguages(language, preferred);
  const list = models ?? [];
  const badges = picks(list, language, preferred);
  const inUse = modelFor(chosen, list, language, preferred);
  // The suggested ones, the recommended one first; then what else is on this computer.
  const top = [
    ...BADGES.flatMap((badge) => list.filter((model) => badges.get(model.id) === badge)),
    ...list.filter((model) => model.downloaded && !badges.has(model.id)),
  ];
  const found = all ? inOrder(list, language, preferred).filter((model) => matches(model, search)) : [];

  const start = async (model: SpeechModel) => {
    setProblem(null);
    const text = await downloadSpeechModel(model.id);
    if (text !== null) setProblem({ id: model.id, text });
  };
  const card = (model: SpeechModel) => {
    const used = inUse?.id === model.id;
    const badge = badges.get(model.id);
    return (
      <ModelCard
        key={model.id}
        model={model}
        badge={badge ? BADGE_WORDS[badge] : null}
        wanted={wanted}
        download={download}
        problem={problem?.id === model.id ? problem.text : null}
        onDownload={computer === undefined ? () => void start(model) : undefined}
        inUse={used}
        onUse={model.downloaded && !used ? () => setVoice({ model: model.id }) : undefined}
        onRemove={computer === undefined ? () => void removeSpeechModel(model.id) : undefined}
      />
    );
  };

  return (
    <SettingBox text={VOICE.models} className="setting-tall">
      <RowText
        text={VOICE.models}
        about={`What turns the sound into text on ${computer ?? "this computer"}. Octet uses the one marked “In use”. The suggestions are for ${languageList(wanted)}.`}
      >
        {computer !== undefined && <p className="setting-about">{speechModelsOn(computer)}</p>}
      </RowText>
      {models === null ? (
        missing !== null ? (
          <p className="dialog-problem" role="alert">
            {missing}
          </p>
        ) : (
          <p className="starting">
            <Spinner /> Looking for speech models…
          </p>
        )
      ) : (
        <>
          {top.length > 0 ? (
            <ul className="voice-models" aria-label="Suggested and downloaded speech models">
              {top.map(card)}
            </ul>
          ) : (
            <p className="field-note">
              Octet has no speech model to suggest for {languageList(wanted)}. Look through all models below.
            </p>
          )}
          <details className="voice-all" onToggle={(event) => setAll(event.currentTarget.open)}>
            <summary>All {models.length} models</summary>
            {all && (
              <>
                <input
                  className="text-input voice-search"
                  type="search"
                  value={search}
                  spellCheck={false}
                  placeholder="Search by name or description"
                  aria-label="Search the speech models"
                  onChange={(event) => setSearch(event.target.value)}
                />
                {found.length > 0 ? (
                  <ul className="voice-models" aria-label="All speech models">
                    {found.map(card)}
                  </ul>
                ) : (
                  <p className="field-note">No speech model has “{search.trim()}” in its name or description.</p>
                )}
              </>
            )}
          </details>
        </>
      )}
      <p className="field-note">
        The figures are Handy's measurements on a reference computer: fewer words wrong is better. A model is
        downloaded once from Hugging Face and stays on {computer ?? "this computer"}.
      </p>
    </SettingBox>
  );
}

// ───────────────────────── own words, microphone, trying it ─────────────────────────

function OwnWords({ words }: { words: readonly string[] }) {
  const saved = words.join("\n");
  const [text, setText] = useState(saved);
  const id = useId();
  /** What is in the box and what is saved, for when the page is left with the box still open. */
  const latest = useRef({ text, saved });
  latest.current = { text, saved };

  const save = (written: string, before: string): string => {
    const tidy = wordsFrom(written);
    if (tidy.join("\n") !== before) setVoice({ words: tidy });
    return tidy.join("\n");
  };

  // Changed elsewhere (the terminal, another window): the box follows.
  useEffect(() => setText(saved), [saved]);
  // Leaving the page without leaving the box (Escape) saves as well.
  useEffect(() => () => void save(latest.current.text, latest.current.saved), []);

  return (
    <SettingBox text={VOICE.ownWords} className="setting-tall">
      <RowText text={VOICE.ownWords} htmlFor={id} />
      <textarea
        id={id}
        className="text-area voice-words"
        rows={4}
        value={text}
        spellCheck={false}
        onChange={(event) => setText(event.target.value)}
        onBlur={() => setText(save(text, saved))}
      />
    </SettingBox>
  );
}

function MicrophoneRow({ off }: { off: boolean }) {
  const list = useMicrophones();
  return (
    <Row
      text={VOICE.microphone}
      about={
        !off && list.length === 0
          ? `${VOICE.microphone.about} Your other microphones are listed here once you have dictated something.`
          : undefined
      }
    >
      {off ? (
        <p className="field-note">Choose where your speech is turned into text first.</p>
      ) : (
        <MicrophonePicker list={list} />
      )}
    </Row>
  );
}

function TryIt({ off }: { off: boolean }) {
  const dictation = useStore((state) => state.voice.dictation);
  const tried = useStore((state) => state.voice.tried);
  // Leaving the page ends what was being tried, and forgets what was heard.
  useEffect(() => endTry, []);
  return (
    <SettingBox text={VOICE.tryIt} className="setting-tall voice-try">
      <div className="setting-tall-head">
        <RowText text={VOICE.tryIt} />
        <Button
          icon="mic"
          disabled={off || dictation.phase !== "idle"}
          title={
            off
              ? "Choose where your speech is turned into text first."
              : dictation.phase !== "idle" && dictation.key !== TRY_KEY
                ? "A dictation is already under way."
                : undefined
          }
          onClick={() => toggleDictation(TRY_KEY)}
        >
          Start
        </Button>
      </div>
      <DictationStrip at={TRY_KEY} />
      {tried !== null && dictation.phase === "idle" && (
        <p className="voice-heard" role="status">
          {tried === "" ? (
            "Octet heard no words."
          ) : (
            <>
              <span className="voice-heard-label">Octet heard: </span>
              {tried}
            </>
          )}
        </p>
      )}
    </SettingBox>
  );
}

/** What becomes of the sound, said under the card. `computer`: on a phone, the one that turns it into text. */
function foot(where: Where, computer: string | undefined): string {
  if (where.kind === "off") return "Dictation is off. Nothing is recorded.";
  if (computer !== undefined) {
    return where.kind === "computer"
      ? `After you stop talking, the recording goes to ${computer} through your Connect and is turned into text there. Octet never saves it.`
      : `After you stop talking, the recording goes to ${computer} through your Connect, and from there to ${serviceName(where.provider)}. Octet never saves it.`;
  }
  if (where.kind === "computer") {
    return "Everything happens on this computer. The sound is never saved and never leaves it.";
  }
  return `After you stop talking, the recording goes to ${serviceName(where.provider)}. Octet never saves it.`;
}

export function VoiceSettings() {
  const settings = useStore((state) => state.settings);
  const where = useStore((state) => state.voice.where);
  const spoken = useStore((state) => state.voice.spoken);
  const canCleanup = useStore((state) => can(state, "voice_cleanup"));
  const computer = usePhoneComputer();
  if (settings === null) {
    return (
      <p className="starting">
        <Spinner /> Loading…
      </p>
    );
  }
  const language = dictationLanguage(settings.voice?.language ?? null, spoken);
  const off = where.kind === "off";
  return (
    <section>
      <SectionTitle tab="voice" />
      <div className="card">
        {off && (
          <p className="voice-off" role="status">
            Dictation is off. Choose where your speech is turned into text, then press the microphone.
          </p>
        )}
        <TranscribeWith where={where} />
        <Spoken spoken={spoken} />
        {where.kind === "computer" && (
          <Models language={language} preferred={spoken} chosen={settings.voice?.model ?? null} />
        )}
        <OwnWords words={settings.voice?.words ?? NO_WORDS} />
        {canCleanup && (
          <Row text={VOICE.cleanup}>
            <Switch
              label={VOICE.cleanup.title}
              checked={settings.voice_cleanup === true}
              onChange={(voice_cleanup) => changeSettings({ voice_cleanup })}
            />
          </Row>
        )}
        {/* (A phone listens through its own microphone: there is nothing to choose.) */}
        {computer === undefined && <MicrophoneRow off={off} />}
        <TryIt off={off} />
      </div>
      <p className="settings-foot">{foot(where, computer)}</p>
    </section>
  );
}

const NO_WORDS: readonly string[] = [];
