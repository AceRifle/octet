// Changing, removing and adding agents, skills and commands in Settings
// (capability `library_edit`), as it is worked out without a page: the rule a
// name keeps, what a row offers by where it comes from, the words of the
// questions, and what a save sends.

import type { Question } from "./confirm";
import type { LibraryAgent, LibraryItem, LibraryKind, ModelInfo, ProviderCatalog, RemovedBuiltins, Request, Settings } from "./types";

/** What `library_save` carries. */
export type SaveRequest = Extract<Request, { library_save: unknown }>["library_save"];

/** The engine can change, remove and add agents, skills and commands. */
export const LIBRARY_EDIT = "library_edit";

/** The word for one of a kind, in a sentence. */
export const KIND_WORD: Record<LibraryKind, string> = { agent: "agent", skill: "skill", command: "command" };

/** Where the removed ones of a kind are kept in the settings. */
const REMOVED_KEY: Record<LibraryKind, keyof RemovedBuiltins> = { agent: "agents", skill: "skills", command: "commands" };

/** The longest name a skill, an agent or a command may have. */
export const NAME_LONGEST = 64;

export const NAME_RULE = "A name is small letters, digits and hyphens, such as code-reviewer.";
export const PROJECT_OWN = "This one belongs to the project. Change its file there.";
export const CAME_WITH_OCTET = "It came with Octet. You can bring it back here later.";
export const CHANGES_LOST = "Your changes to it are lost.";
export const CHANGED_TAG = "Changed";
export const BACK_TO_OCTET = "Back to Octet's own";
export const BRING_BACK = "Bring back the ones Octet came with";
export const MAY_CHANGE_FILES = "May change files";
export const FILE_PATTERNS_LABEL = "Applies to files";
export const FILE_PATTERNS_NOTE = "Kept as written in this agent's file when you save.";
/** The quiet line under each list (no file format on screen otherwise). */
export const PROJECT_CARRIES: Record<LibraryKind, string> = {
  agent: "A project can carry agents of its own in its .octet folder.",
  skill: "A project can carry skills of its own in its .octet folder.",
  command: "A project can carry commands of its own in its .octet folder.",
};
/** What the name field shows before anything is typed. */
export const NAME_EXAMPLE: Record<LibraryKind, string> = { agent: "code-reviewer", skill: "planning", command: "standup" };

/** Why a name cannot be had: another of the kind has it (the page's own check, and the engine's refusal). */
export function nameTaken(kind: LibraryKind): string {
  return `Another ${KIND_WORD[kind]} already has this name.`;
}

/** The label over the description. */
export function descriptionLabel(kind: LibraryKind): string {
  return kind === "skill" ? "When to use it" : "Description";
}

/** Whether a name keeps the rule: small letters, digits and single hyphens, not at either end. */
export function nameKeepsRule(name: string): boolean {
  return name.length <= NAME_LONGEST && /^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(name);
}

/** What the editor holds. */
export interface Draft {
  kind: LibraryKind;
  name: string;
  description: string;
  body: string;
  /** An agent's; left out for a skill or a command. */
  agent?: LibraryAgent;
}

/** An empty editor for a new one of a kind. */
export function emptyDraft(kind: LibraryKind): Draft {
  return {
    kind,
    name: "",
    description: "",
    body: "",
    ...(kind === "agent" ? { agent: { model: null, effort: null, read_only: true } } : {}),
  };
}

/**
 * The model an agent runs on, as the person sees it: the list's choice
 * (`settings.agent_models`) when there is one, else the agent's own, else
 * `null` ("Same as the thread").
 */
export function modelInForce(listChoice: string | null | undefined, own: string | null | undefined): string | null {
  if (listChoice !== undefined && listChoice !== null && listChoice !== "") return listChoice;
  return own === undefined || own === null || own === "" ? null : own;
}

/**
 * The list's choice after the person picks `value` in an agent's row (`""`:
 * "Same as the thread"); `null` removes it. Picking the agent's own model, or
 * "Same as the thread" for one without its own, needs no choice of the list.
 */
export function listChoiceAfter(own: string | null | undefined, value: string): string | null {
  if (value === "" || value === (own ?? "")) return null;
  return value;
}

/** The names whose list choice goes once an agent is saved: its name, and its name before a rename. */
export function listChoicesDropped(save: SaveRequest): string[] {
  if (save.kind !== "agent") return [];
  return save.was !== undefined && save.was !== save.name ? [save.name, save.was] : [save.name];
}

/**
 * The editor for one as its file has it. An agent's model is the one in force
 * (`listChoice`, the list's choice of the person, wins over its own), so the
 * editor and the row show the same.
 */
export function draftOf(item: LibraryItem, listChoice: string | null = null): Draft {
  const agent = item.agent ?? { model: null, effort: null, read_only: true };
  return {
    kind: item.kind,
    name: item.name,
    description: item.description,
    body: item.body,
    ...(item.kind === "agent" ? { agent: { ...agent, model: modelInForce(listChoice, agent.model) } } : {}),
  };
}

/** Whether the editor holds something that is not saved. */
export function draftChanged(draft: Draft, original: Draft): boolean {
  return (
    draft.name.trim() !== original.name ||
    draft.description !== original.description ||
    draft.body !== original.body ||
    (draft.agent?.model ?? null) !== (original.agent?.model ?? null) ||
    (draft.agent?.effort ?? null) !== (original.agent?.effort ?? null) ||
    (draft.agent?.read_only ?? true) !== (original.agent?.read_only ?? true)
  );
}

/**
 * What stops the editor from saving, as said beside its buttons; `null` when
 * nothing does. `taken`: the names of the others of the kind listed now;
 * `was`: the name it had (`null` for a new one).
 */
export function draftProblem(draft: Draft, taken: readonly string[], was: string | null): string | null {
  const name = draft.name.trim();
  const word = KIND_WORD[draft.kind];
  if (name === "") return `Give the ${word} a name.`;
  if (!nameKeepsRule(name)) return NAME_RULE;
  if (name !== was && taken.includes(name)) return nameTaken(draft.kind);
  if (draft.kind !== "command" && draft.description.trim() === "") {
    return draft.kind === "skill" ? "Say when to use it." : "Say what it does.";
  }
  if (draft.body.trim() === "") return draft.kind === "command" ? "Write what the AI is asked." : "Write its instructions.";
  return null;
}

/**
 * What `library_save` is sent for the editor: `was` only when it was renamed;
 * `new` when it is a new one (`was` null), so the engine refuses a name that is
 * had already instead of writing over it.
 */
export function saveRequest(draft: Draft, was: string | null): SaveRequest {
  const name = draft.name.trim();
  return {
    kind: draft.kind,
    name,
    ...(was !== null && was !== name ? { was } : {}),
    ...(was === null ? { new: true as const } : {}),
    description: draft.description.trim(),
    body: draft.body,
    ...(draft.kind === "agent" && draft.agent ? { agent: draft.agent } : {}),
  };
}

/** What a row of a list offers by where it comes from: the person's and Octet's are changed here, a project's in the project. */
export function rowOffers(source: string | undefined): { edit: boolean; remove: boolean; tooltip: string | null } {
  if (source === "project") return { edit: false, remove: false, tooltip: PROJECT_OWN };
  return { edit: true, remove: true, tooltip: null };
}

/** What is said of one of the person's own when it is deleted. */
export const GONE_FOR_GOOD = "It cannot be brought back.";

/** The question before one goes (in Octet's own dialog). */
export function deleteQuestion(kind: LibraryKind, name: string, builtin: boolean): Question {
  return {
    title: `Delete the ${KIND_WORD[kind]} "${name}"?`,
    body: builtin ? CAME_WITH_OCTET : GONE_FOR_GOOD,
    yes: "Delete",
    destroys: true,
  };
}

/** The question before a changed one of Octet's own is put back as it came. */
export function restoreQuestion(kind: LibraryKind, name: string): Question {
  return { title: `Go back to Octet's own ${KIND_WORD[kind]} "${name}"?`, body: CHANGES_LOST, yes: "Go back", destroys: true };
}

const NONE_REMOVED: readonly string[] = Object.freeze([]);

/** Octet's own of a kind that the person removed. */
export function removedOf(settings: Settings | null, kind: LibraryKind): readonly string[] {
  // (One empty list for every none: a page reads this from the store on every change.)
  return settings?.removed_builtins?.[REMOVED_KEY[kind]] ?? NONE_REMOVED;
}

/** The first choice of an agent's effort: nothing is stored, the model's own default holds. */
export const DEFAULT_EFFORT = "Default";

/** The model a choice names, when it is one of the catalog's (`provider/model`). */
export function agentModel(catalog: readonly ProviderCatalog[], choice: string | null): ModelInfo | null {
  if (choice === null || choice === "") return null;
  const cut = choice.indexOf("/");
  if (cut < 0) return null;
  const provider = catalog.find((entry) => entry.provider === choice.slice(0, cut));
  return provider?.models.find((model) => model.id === choice.slice(cut + 1)) ?? null;
}

/** The words for a model choice (`provider/model`, `profile/name`): the model's or the profile's name, else as stored. */
export function choiceWords(catalog: readonly ProviderCatalog[], choice: string): string {
  if (choice.startsWith("profile/")) return choice.slice("profile/".length);
  return agentModel(catalog, choice)?.name ?? choice;
}

/**
 * The choices of an agent's effort, as `[value, words]`: "Default" (nothing
 * stored) first, then the chosen model's own. One that is stored but not
 * offered by the model stays listed, so opening the editor changes nothing.
 */
export function agentEfforts(catalog: readonly ProviderCatalog[], choice: string | null, stored: string | null): [string, string][] {
  const efforts = agentModel(catalog, choice)?.efforts ?? [];
  const list: [string, string][] = [["", DEFAULT_EFFORT], ...efforts.map((effort): [string, string] => [effort, effort])];
  if (stored !== null && stored !== "" && !efforts.includes(stored)) list.push([stored, stored]);
  return list;
}

/** The effort that is kept when the model changes: the same one when the new model offers it, else "Default". */
export function effortAfter(catalog: readonly ProviderCatalog[], choice: string | null, effort: string | null): string | null {
  return effort !== null && (agentModel(catalog, choice)?.efforts ?? []).includes(effort) ? effort : null;
}

const NONE_PATHS: readonly string[] = Object.freeze([]);

/** Clean, non-empty file-match patterns for an agent (returns one shared empty list when none). */
export function agentPaths(paths: readonly string[] | null | undefined): readonly string[] {
  if (!paths || paths.length === 0) return NONE_PATHS;
  const cleaned = paths.map((pattern) => pattern.trim()).filter((pattern) => pattern !== "");
  return cleaned.length === 0 ? NONE_PATHS : cleaned;
}

/** One comma-separated line of an agent's file-match patterns, or "" when none. */
export function formatAgentPaths(paths: readonly string[] | null | undefined): string {
  return agentPaths(paths).join(", ");
}

/**
 * The tag for where one comes from; one of Octet's own is "Built in", also once
 * the person changed it. A project's own stays "From this project" even when
 * Octet ships one of its name (the engine says `builtin` for any name it ships).
 */
export function sourceTag(source: string | undefined, builtin = false): string | null {
  if (builtin && source !== "project") return "Built in";
  switch (source) {
    case "built-in":
      return "Built in";
    case "user":
      return "Yours";
    case "project":
      return "From this project";
    case undefined:
    case "":
      return null;
    default:
      return source;
  }
}
