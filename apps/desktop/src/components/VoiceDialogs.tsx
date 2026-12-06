// "Set up dictation": shown when the microphone is pressed with "This
// computer" chosen and no speech model there yet (`lib/dictation.ts`). Also
// the card of one speech model and the microphone picker, which Settings →
// Voice shows too.

import { useEffect, useState } from "react";

import {
  cancelSpeechDownload,
  chooseMicrophone,
  chosenMicrophone,
  closeVoiceSetup,
  downloadSpeechModel,
  listMicrophones,
  startAfterSetup,
} from "../lib/dictation";
import type { Microphone } from "../lib/recorder";
import { openSettings, useStore } from "../lib/store";
import type { SpeechModel, VoiceDownload } from "../lib/types";
import {
  accuracyLine,
  dictationLanguage,
  languageList,
  megabytes,
  modelFor,
  setupModel,
  speedLine,
  wantedLanguages,
} from "../lib/voice";
import { Button, Dialog, Icon, Spinner } from "./ui";

/**
 * One speech model: what it is, how well and how fast it writes the wanted
 * languages, and what can be done about it on the right.
 */
export function ModelCard({
  model,
  badge,
  wanted,
  download,
  problem,
  onDownload,
  inUse,
  onUse,
  onRemove,
}: {
  model: SpeechModel;
  /** What it is suggested as, in words; `null`: it is not. */
  badge: string | null;
  /** The languages its accuracy is shown for. */
  wanted: readonly string[];
  /** The download that is running, of this model or of another. */
  download: VoiceDownload | null;
  /** Why this model's download did not work, as a sentence. */
  problem: string | null;
  /** Given where the model can be downloaded from here (not on a phone: that is done at the computer). */
  onDownload?: () => void;
  /** A dictation started now would be written down with this model. */
  inUse?: boolean;
  /** Given where choosing this model would make it the one in use. */
  onUse?: () => void;
  /** Given where a downloaded model can be taken off the computer again. */
  onRemove?: () => void;
}) {
  const mine = download?.id === model.id ? download : null;
  const percent = mine && mine.of > 0 ? Math.min(100, (mine.have / mine.of) * 100) : 0;
  return (
    <li className="voice-model">
      <div className="voice-model-row">
        <div className="voice-model-text">
          <p className="voice-model-name">
            {model.name}
            <span className="voice-model-size">{megabytes(model.bytes)}</span>
            {badge !== null && <span className="tag">{badge}</span>}
            {inUse && <span className="tag">In use</span>}
          </p>
          <p className="voice-model-about">{model.about}</p>
          <p className="voice-model-figures">
            {accuracyLine(model, wanted)}. {speedLine(model)}.
          </p>
          {model.languages.length > 1 && !model.detects && (
            <p className="voice-model-figures">
              Cannot tell languages apart: choose the language beside the microphone.
            </p>
          )}
        </div>
        <div className="voice-model-side">
          {model.downloaded ? (
            <>
              <span className="voice-model-done">
                <Icon name="check" size={15} /> Downloaded
              </span>
              {onUse && (
                <Button size="small" onClick={onUse}>
                  Use this one
                </Button>
              )}
              {onRemove && (
                <Button size="small" kind="quiet" aria-label={`Remove ${model.name}`} onClick={onRemove}>
                  Remove
                </Button>
              )}
            </>
          ) : mine ? (
            <>
              <span className="voice-progress">
                <span
                  className="meter"
                  role="progressbar"
                  aria-label={`Downloading ${model.name}`}
                  aria-valuemin={0}
                  aria-valuemax={100}
                  aria-valuenow={Math.round(percent)}
                >
                  <span className="meter-fill" style={{ width: `${percent}%` }} />
                </span>
                <span className="voice-progress-words">
                  {megabytes(mine.have)} of {megabytes(mine.of)}
                </span>
              </span>
              <Button size="small" onClick={cancelSpeechDownload}>
                Cancel
              </Button>
            </>
          ) : onDownload === undefined ? (
            <span className="voice-model-done">Not downloaded</span>
          ) : (
            <Button
              size="small"
              icon="download"
              aria-label={`${model.partly > 0 ? "Continue download of" : "Download"} ${model.name}`}
              disabled={download !== null}
              onClick={onDownload}
            >
              {model.partly > 0 ? "Continue download" : "Download"}
            </Button>
          )}
        </div>
      </div>
      {problem !== null && (
        <p className="dialog-problem voice-model-problem" role="alert">
          {problem}
        </p>
      )}
    </li>
  );
}

/** The microphones of this computer that can be chosen; none until the browser names them. */
export function useMicrophones(): Microphone[] {
  const phase = useStore((state) => state.voice.dictation.phase);
  const [list, setList] = useState<Microphone[]>([]);

  // The browser names the microphones only once a recording was made: look again after each.
  useEffect(() => {
    if (phase !== "idle") return;
    let here = true;
    const look = () => void listMicrophones().then((found) => here && setList(found));
    look();
    navigator.mediaDevices?.addEventListener?.("devicechange", look);
    return () => {
      here = false;
      navigator.mediaDevices?.removeEventListener?.("devicechange", look);
    };
  }, [phase]);
  return list;
}

/** The microphone dictation listens through, for choosing another. */
export function MicrophonePicker({ list }: { list: readonly Microphone[] }) {
  const [chosen, setChosen] = useState(chosenMicrophone);
  return (
    <select
      className="select"
      aria-label="Microphone"
      value={chosen ?? ""}
      onChange={(event) => {
        const id = event.target.value === "" ? null : event.target.value;
        chooseMicrophone(id);
        setChosen(id);
      }}
    >
      <option value="">The computer's default</option>
      {list.map((entry) => (
        <option key={entry.id} value={entry.id}>
          {entry.name}
        </option>
      ))}
      {chosen !== null && !list.some((entry) => entry.id === chosen) && (
        <option value={chosen}>The microphone you chose before</option>
      )}
    </select>
  );
}

function SetUp() {
  const voice = useStore((state) => state.settings?.voice);
  const models = useStore((state) => state.voice.models);
  const download = useStore((state) => state.voice.download);
  /** Why the download did not work. */
  const [problem, setProblem] = useState<string | null>(null);
  const preferred = useStore((state) => state.voice.spoken);
  const language = dictationLanguage(voice?.language ?? null, preferred);
  const wanted = wantedLanguages(language, preferred);

  const microphones = useMicrophones();

  const ready = modelFor(voice?.model ?? null, models ?? [], language, preferred);
  const offered = setupModel(models ?? [], language, preferred);

  const start = async (model: SpeechModel) => {
    setProblem(null);
    setProblem(await downloadSpeechModel(model.id));
  };
  const toSettings = () => {
    closeVoiceSetup();
    openSettings("voice");
  };

  if (ready !== null) {
    return (
      <Dialog
        title="Dictation is ready"
        onClose={closeVoiceSetup}
        actions={
          <>
            <Button kind="primary" icon="mic" onClick={startAfterSetup}>
              Start dictating
            </Button>
            <Button onClick={closeVoiceSetup}>Close</Button>
          </>
        }
      >
        <div className="voice-setup">
          <p>
            {ready.name} is on this computer. Speak after you press “Start dictating”, and press the microphone again
            when you are done.
          </p>
          <div className="field">
            <p className="field-label">Microphone</p>
            <MicrophonePicker list={microphones} />
          </div>
        </div>
      </Dialog>
    );
  }

  return (
    <Dialog
      title="Set up dictation"
      wide
      onClose={closeVoiceSetup}
      actions={
        <>
          <Button kind={offered === null && models !== null ? "primary" : "quiet"} onClick={toSettings}>
            Other models
          </Button>
          <Button onClick={closeVoiceSetup}>Close</Button>
        </>
      }
    >
      <div className="voice-setup">
        {models === null ? (
          <p className="starting">
            <Spinner /> Looking for speech models…
          </p>
        ) : offered === null ? (
          <p>
            Octet needs a speech model to turn what you say into text, and has none to suggest for{" "}
            {languageList(wanted)}. Choose one yourself under “Other models”.
          </p>
        ) : (
          <>
            <p>
              Octet needs a speech model to turn what you say into text. It is downloaded once and stays on this
              computer.
            </p>
            <ul className="voice-models" aria-label="Speech models">
              <ModelCard
                model={offered}
                badge={`Recommended for ${languageList(wanted)}`}
                wanted={wanted}
                download={download}
                problem={problem}
                onDownload={() => void start(offered)}
              />
            </ul>
          </>
        )}
      </div>
    </Dialog>
  );
}

export function VoiceDialogs() {
  const settingUp = useStore((state) => state.voice.settingUp);
  return settingUp ? <SetUp /> : null;
}
