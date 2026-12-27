// Settings → Skills and rules, and Agents: changing, removing and adding an
// agent, a skill or a command (capability `library_edit`). The editor opens in
// the row's place, as the profile editor does; what it says and refuses is
// `lib/libraryedit.ts`.

import { useEffect, useState, type KeyboardEvent } from "react";

import { modelChoiceName } from "../lib/format";
import { isImeEvent } from "../lib/ime";
import {
  agentEfforts,
  agentPaths,
  BACK_TO_OCTET,
  BRING_BACK,
  descriptionLabel,
  draftChanged,
  draftOf,
  draftProblem,
  effortAfter,
  emptyDraft,
  FILE_PATTERNS_LABEL,
  FILE_PATTERNS_NOTE,
  formatAgentPaths,
  LIBRARY_EDIT,
  MAY_CHANGE_FILES,
  NAME_EXAMPLE,
  removedOf,
  rowOffers,
  saveRequest,
  type Draft,
} from "../lib/libraryedit";
import { settingTarget, type SettingText } from "../lib/settingstexts";
import {
  can,
  deleteLibraryAsking,
  readLibraryItem,
  restoreLibrary,
  restoreLibraryAsking,
  saveLibraryItem,
  useStore,
} from "../lib/store";
import type { LibraryItem, LibraryKind } from "../lib/types";
import { MarkedBox } from "./SettingRow";
import { Button, IconButton, Spinner, Switch } from "./ui";

/** Whether the engine can change, remove and add agents, skills and commands. */
export function useLibraryEdits(): boolean {
  return useStore((state) => can(state, LIBRARY_EDIT));
}

/** The models an agent can be put on, as the agent rows' choice has them (profiles, then each provider's). */
export function ModelOptions({ chosen }: { chosen: string }) {
  const catalog = useStore((state) => state.catalog);
  const profiles = useStore((state) => state.profiles);
  const known = new Set<string>([
    ...profiles.map((profile) => `profile/${profile.alias}`),
    ...catalog.flatMap((provider) => provider.models.map((model) => `${provider.provider}/${model.id}`)),
  ]);
  return (
    <>
      {profiles.length > 0 && (
        <optgroup label="Model Profiles">
          {profiles.map((profile) => (
            <option key={profile.alias} value={`profile/${profile.alias}`}>
              {profile.alias}
            </option>
          ))}
        </optgroup>
      )}
      {catalog.map((provider) => (
        <optgroup key={provider.provider} label={provider.name}>
          {provider.models.map((model) => (
            <option key={model.id} value={`${provider.provider}/${model.id}`}>
              {modelChoiceName(provider, model)}
            </option>
          ))}
        </optgroup>
      ))}
      {chosen !== "" && !known.has(chosen) && <option value={chosen}>{chosen}</option>}
    </>
  );
}

/**
 * Edit and Delete at a row's right end, beside what is there; a project's own
 * row has neither (its tooltip, on the row, says why).
 */
export function LibraryButtons({
  kind,
  name,
  source,
  builtin,
  project,
  onEdit,
}: {
  kind: LibraryKind;
  name: string;
  source: string | undefined;
  builtin: boolean;
  /** The project on screen: sent with Delete, so that the engine itself refuses a project's own item. */
  project: string | null;
  onEdit: () => void;
}) {
  const offers = rowOffers(source);
  if (!offers.edit && !offers.remove) return null;
  const remove = () => void deleteLibraryAsking(kind, name, builtin, project);
  return (
    <span className="account-actions library-buttons">
      {offers.edit && <IconButton icon="pencil" label="Edit" onClick={onEdit} />}
      {offers.remove && <IconButton icon="trash" label="Delete" onClick={remove} />}
    </span>
  );
}

/** "New skill" (command, agent) under a list: its text is in the section's table, so the search finds it. */
export function NewButton({ text, onClick }: { text: SettingText; onClick: () => void }) {
  return (
    <MarkedBox className="library-new" target={settingTarget(text)}>
      <Button icon="plus" onClick={onClick}>
        {text.title}
      </Button>
    </MarkedBox>
  );
}

/** At the end of a list while any of Octet's own of the kind is removed. */
export function BringBack({ kind }: { kind: LibraryKind }) {
  const removed = useStore((state) => removedOf(state.settings, kind));
  const [busy, setBusy] = useState(false);
  if (removed.length === 0) return null;
  return (
    <p className="library-bring-back">
      <Button
        kind="quiet"
        size="small"
        disabled={busy}
        title={removed.join(", ")}
        onClick={async () => {
          setBusy(true);
          await restoreLibrary(kind);
          setBusy(false);
        }}
      >
        {BRING_BACK}
      </Button>
    </p>
  );
}

/**
 * The editor of one agent, skill or command, in its row's place (`name`), or
 * of a new one (`name` null). `taken`: the names the others of the kind have.
 */
export function LibraryEditor({
  kind,
  name,
  project,
  taken,
  chosenInList = null,
  paths,
  onDone,
}: {
  kind: LibraryKind;
  name: string | null;
  project: string | null;
  taken: readonly string[];
  /**
   * An agent's model as chosen in its row (the person's setting, which wins
   * over its own): the editor shows it as the model, and a save writes it into
   * the agent and lets go of the row's choice.
   */
  chosenInList?: string | null;
  /** Optional file-match glob patterns declared on this agent (`paths:` in its file header). */
  paths?: readonly string[];
  onDone: () => void;
}) {
  const catalog = useStore((state) => state.catalog);
  /** As its file has it; `null` until it has arrived (a new one has it at once). */
  const [item, setItem] = useState<LibraryItem | null>(null);
  const [original, setOriginal] = useState<Draft | null>(name === null ? emptyDraft(kind) : null);
  const [draft, setDraft] = useState<Draft>(() => emptyDraft(kind));
  /** Why it could not be read, or what the engine refused. */
  const [refusal, setRefusal] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const [busy, setBusy] = useState(false);

  // The row's choice as the editor opened (a later change of it does not reload what is being written).
  const [listChoice] = useState(chosenInList);
  useEffect(() => {
    if (name === null) return;
    let current = true;
    readLibraryItem(kind, name, project).then(
      (read) => {
        if (!current) return;
        setItem(read);
        setOriginal(draftOf(read, listChoice));
        setDraft(draftOf(read, listChoice));
      },
      (err: unknown) => {
        if (!current) return;
        setFailed(true);
        setRefusal(err instanceof Error ? err.message : String(err));
      },
    );
    return () => {
      current = false;
    };
  }, [kind, name, project, listChoice]);

  const unsaved = original !== null && draftChanged(draft, original);
  const problem = original === null ? null : draftProblem(draft, taken, name);
  const change = (patch: Partial<Draft>) => {
    setDraft({ ...draft, ...patch });
    setRefusal(null);
  };

  const save = async () => {
    if (problem !== null || busy) return;
    setBusy(true);
    const saved = await saveLibraryItem(saveRequest(draft, name));
    setBusy(false);
    if ("problem" in saved) setRefusal(saved.problem);
    else onDone();
  };
  const backToOctet = async () => {
    if (name === null || busy) return;
    setBusy(true);
    const restored = await restoreLibraryAsking(kind, name);
    setBusy(false);
    if (restored) onDone();
  };
  // Escape cancels when nothing would be lost; either way it does not close Settings.
  const onKey = (event: KeyboardEvent<HTMLDivElement>) => {
    if (isImeEvent(event) || event.key !== "Escape") return;
    event.preventDefault();
    event.stopPropagation();
    if (!unsaved) onDone();
  };

  const className = name === null ? "card library-editor" : "library-editor";
  if (original === null) {
    return (
      <div className={className} onKeyDown={onKey}>
        {failed ? (
          <div className="editor-actions">
            <span className="editor-problem" role="alert">
              {refusal}
            </span>
            <Button onClick={onDone}>Cancel</Button>
          </div>
        ) : (
          <p className="starting">
            <Spinner /> Loading…
          </p>
        )}
      </div>
    );
  }

  const agent = draft.agent;
  const shownPaths = agentPaths(paths);
  const shown = problem ?? refusal;
  return (
    <div className={className} onKeyDown={onKey}>
      <label className="field">
        <span className="field-label">Name</span>
        <input
          className="text-input"
          value={draft.name}
          placeholder={NAME_EXAMPLE[kind]}
          spellCheck={false}
          autoFocus
          onChange={(event) => change({ name: event.target.value })}
        />
      </label>
      <label className="field library-field-wide">
        <span className="field-label">{descriptionLabel(kind)}</span>
        <input className="text-input" value={draft.description} onChange={(event) => change({ description: event.target.value })} />
      </label>
      {agent !== undefined && (
        <div className="library-agent">
          <label className="field">
            <span className="field-label">Model</span>
            <select
              className="select"
              value={agent.model ?? ""}
              onChange={(event) => {
                const model = event.target.value === "" ? null : event.target.value;
                change({ agent: { ...agent, model, effort: effortAfter(catalog, model, agent.effort) } });
              }}
            >
              <option value="">Same as the thread</option>
              <ModelOptions chosen={agent.model ?? ""} />
            </select>
          </label>
          <label className="field">
            <span className="field-label">Effort</span>
            <select
              className="select"
              value={agent.effort ?? ""}
              onChange={(event) => change({ agent: { ...agent, effort: event.target.value === "" ? null : event.target.value } })}
            >
              {agentEfforts(catalog, agent.model, agent.effort).map(([value, words]) => (
                <option key={value} value={value}>
                  {words}
                </option>
              ))}
            </select>
          </label>
          <div className="field">
            <span className="field-label">{MAY_CHANGE_FILES}</span>
            <Switch
              label={MAY_CHANGE_FILES}
              checked={!agent.read_only}
              onChange={(may) => change({ agent: { ...agent, read_only: !may } })}
            />
          </div>
        </div>
      )}
      {agent !== undefined && shownPaths.length > 0 && (
        <div className="field library-field-wide">
          <span className="field-label">{FILE_PATTERNS_LABEL}</span>
          <div className="agent-paths" aria-label={`${FILE_PATTERNS_LABEL}: ${formatAgentPaths(shownPaths)}`}>
            {shownPaths.map((pattern) => (
              <code key={pattern} className="agent-path-chip">
                {pattern}
              </code>
            ))}
          </div>
          <span className="agent-paths-note">{FILE_PATTERNS_NOTE}</span>
        </div>
      )}
      <label className="field library-field-wide">
        <span className="field-label">Instructions</span>
        <textarea
          className="text-area"
          rows={12}
          value={draft.body}
          spellCheck={false}
          onChange={(event) => change({ body: event.target.value })}
        />
      </label>
      <div className="editor-actions">
        {shown !== null && (
          <span className="editor-problem" role={refusal !== null && problem === null ? "alert" : undefined}>
            {shown}
          </span>
        )}
        {item?.builtin === true && item.changed && (
          <Button kind="quiet" disabled={busy} onClick={() => void backToOctet()}>
            {BACK_TO_OCTET}
          </Button>
        )}
        <Button onClick={onDone}>Cancel</Button>
        <Button kind="primary" disabled={problem !== null || busy || (name !== null && !unsaved)} onClick={() => void save()}>
          Save
        </Button>
      </div>
    </div>
  );
}
