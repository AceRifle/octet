// Changing, removing and adding agents, skills and commands, as it is worked
// out without a page: the name's rule, what stops a save, what a row offers
// by where it comes from, the words of the two questions, and what is sent.

import { describe, expect, it } from "vitest";

import {
  agentEfforts,
  agentPaths,
  CAME_WITH_OCTET,
  CHANGES_LOST,
  choiceWords,
  deleteQuestion,
  descriptionLabel,
  draftChanged,
  draftOf,
  draftProblem,
  effortAfter,
  emptyDraft,
  FILE_PATTERNS_LABEL,
  FILE_PATTERNS_NOTE,
  formatAgentPaths,
  GONE_FOR_GOOD,
  listChoiceAfter,
  listChoicesDropped,
  modelInForce,
  NAME_RULE,
  nameKeepsRule,
  nameTaken,
  PROJECT_CARRIES,
  PROJECT_OWN,
  removedOf,
  restoreQuestion,
  rowOffers,
  saveRequest,
  sourceTag,
  type Draft,
} from "./libraryedit";
import type { LibraryItem, ProviderCatalog, Settings } from "./types";

const CATALOG: ProviderCatalog[] = [
  {
    provider: "codex",
    name: "Codex",
    models: [
      { id: "gpt-6.1-sol", name: "6.1 Sol", description: "", efforts: ["low", "medium", "high"], default_effort: "medium", options: [], is_default: true },
      { id: "gpt-6-mini", name: "6 mini", description: "", efforts: [], default_effort: null, options: [], is_default: false },
    ],
  },
];

const skill = (patch: Partial<Draft> = {}): Draft => ({ kind: "skill", name: "planning", description: "Before a change of several files.", body: "Write the plan.", ...patch });

describe("the name of an agent, a skill or a command", () => {
  it("is small letters, digits and single hyphens inside, at most 64 long", () => {
    for (const name of ["plan", "code-reviewer", "a1", "x", "release-notes-2"]) expect(nameKeepsRule(name), name).toBe(true);
    for (const name of ["", "Plan", "code reviewer", "code_reviewer", "-plan", "plan-", "a--b", "plan/two", "plän", "a".repeat(65)]) {
      expect(nameKeepsRule(name), name).toBe(false);
    }
    expect(nameKeepsRule("a".repeat(64))).toBe(true);
  });
});

describe("what stops the editor from saving", () => {
  it("says it beside the buttons, one thing at a time, in the kind's words", () => {
    expect(draftProblem(emptyDraft("skill"), [], null)).toBe("Give the skill a name.");
    expect(draftProblem(emptyDraft("agent"), [], null)).toBe("Give the agent a name.");
    expect(draftProblem(skill({ name: "My Plan" }), [], null)).toBe(NAME_RULE);
    expect(draftProblem(skill(), ["planning"], null)).toBe("Another skill already has this name.");
    // Its own name is not taken by itself; spaces around a name are not part of it.
    expect(draftProblem(skill({ name: " planning " }), ["planning"], "planning")).toBeNull();
    expect(draftProblem(skill({ description: " " }), [], null)).toBe("Say when to use it.");
    expect(draftProblem({ ...emptyDraft("agent"), name: "tester", body: "Test." }, [], null)).toBe("Say what it does.");
    expect(draftProblem(skill({ body: "" }), [], null)).toBe("Write its instructions.");
    // A command says what the AI is asked; it needs no description.
    expect(draftProblem({ kind: "command", name: "standup", description: "", body: "" }, [], null)).toBe("Write what the AI is asked.");
    expect(draftProblem({ kind: "command", name: "standup", description: "", body: "Say what changed." }, [], null)).toBeNull();
  });

  it("knows what is unsaved", () => {
    const item: LibraryItem = {
      kind: "agent",
      name: "explorer",
      description: "Finds things",
      body: "Look.",
      source: "built-in",
      builtin: true,
      changed: false,
      agent: { model: null, effort: null, read_only: true },
    };
    const original = draftOf(item);
    expect(draftChanged(original, original)).toBe(false);
    expect(draftChanged({ ...original, name: " explorer " }, original)).toBe(false);
    expect(draftChanged({ ...original, agent: { ...original.agent!, read_only: false } }, original)).toBe(true);
    expect(draftChanged({ ...original, body: "Look closer." }, original)).toBe(true);
    // A skill has no agent's part.
    expect(draftOf({ ...item, kind: "skill", agent: undefined }).agent).toBeUndefined();
  });
});

describe("what a save sends", () => {
  it("sends the name before only when it was renamed, and an agent's part only for an agent", () => {
    expect(saveRequest(skill(), "planning")).toEqual({ kind: "skill", name: "planning", description: "Before a change of several files.", body: "Write the plan." });
    expect(saveRequest(skill({ name: "plans" }), "planning")).toMatchObject({ name: "plans", was: "planning" });
    expect(saveRequest(skill(), null)).not.toHaveProperty("was");
    const agent = { ...emptyDraft("agent"), name: "tester", description: "Tests", body: "Run them.", agent: { model: "codex/gpt-6.1-sol", effort: "high", read_only: false } };
    expect(saveRequest(agent, null).agent).toEqual({ model: "codex/gpt-6.1-sol", effort: "high", read_only: false });
    expect(saveRequest(skill(), null)).not.toHaveProperty("agent");
  });

  it("says it is new only for one written from a New button", () => {
    expect(saveRequest(skill(), null)).toMatchObject({ name: "planning", new: true });
    expect(saveRequest(skill(), "planning")).not.toHaveProperty("new");
    expect(saveRequest(skill({ name: "plans" }), "planning")).not.toHaveProperty("new");
    expect(nameTaken("agent")).toBe("Another agent already has this name.");
  });
});

describe("an agent's model and effort", () => {
  it("offers Default first, then the chosen model's efforts", () => {
    expect(agentEfforts(CATALOG, "codex/gpt-6.1-sol", null)).toEqual([
      ["", "Default"],
      ["low", "low"],
      ["medium", "medium"],
      ["high", "high"],
    ]);
    // The thread's own model, a profile, a model without efforts: only Default.
    expect(agentEfforts(CATALOG, null, null)).toEqual([["", "Default"]]);
    expect(agentEfforts(CATALOG, "profile/coder", null)).toEqual([["", "Default"]]);
    expect(agentEfforts(CATALOG, "codex/gpt-6-mini", null)).toEqual([["", "Default"]]);
    // What is stored stays listed, so opening the editor changes nothing.
    expect(agentEfforts(CATALOG, null, "xhigh").at(-1)).toEqual(["xhigh", "xhigh"]);
  });

  it("is named by the model's or the profile's name", () => {
    expect(choiceWords(CATALOG, "codex/gpt-6.1-sol")).toBe("6.1 Sol");
    expect(choiceWords(CATALOG, "profile/coder")).toBe("coder");
    expect(choiceWords(CATALOG, "other/unknown")).toBe("other/unknown");
  });

  it("is one model on screen: the list's choice, else its own, else the thread's", () => {
    expect(modelInForce("codex/gpt-6-mini", "codex/gpt-6.1-sol")).toBe("codex/gpt-6-mini");
    expect(modelInForce(undefined, "codex/gpt-6.1-sol")).toBe("codex/gpt-6.1-sol");
    expect(modelInForce("", "codex/gpt-6.1-sol")).toBe("codex/gpt-6.1-sol");
    expect(modelInForce(null, null)).toBeNull();
    expect(modelInForce(undefined, "")).toBeNull();
  });

  it("opens the editor on the model in force", () => {
    const item: LibraryItem = {
      kind: "agent",
      name: "code-reviewer",
      description: "Reviews",
      body: "Look.",
      source: "built-in",
      builtin: true,
      changed: false,
      agent: { model: "codex/gpt-6.1-sol", effort: "high", read_only: true },
    };
    expect(draftOf(item).agent).toEqual({ model: "codex/gpt-6.1-sol", effort: "high", read_only: true });
    expect(draftOf(item, "profile/coder").agent?.model).toBe("profile/coder");
    expect(draftOf({ ...item, agent: { model: null, effort: null, read_only: true } }, null).agent?.model).toBeNull();
  });

  it("keeps a list's choice from the row only when it differs from the agent's own", () => {
    expect(listChoiceAfter("codex/gpt-6.1-sol", "codex/gpt-6-mini")).toBe("codex/gpt-6-mini");
    // Its own model again, or the thread's when it has none: the list has no choice.
    expect(listChoiceAfter("codex/gpt-6.1-sol", "codex/gpt-6.1-sol")).toBeNull();
    expect(listChoiceAfter(null, "")).toBeNull();
    expect(listChoiceAfter(null, "profile/coder")).toBe("profile/coder");
  });

  it("lets go of the list's choice for a saved agent, under its name and its name before", () => {
    const agent = { kind: "agent" as const, name: "checker", description: "Checks", body: "Check." };
    expect(listChoicesDropped(agent)).toEqual(["checker"]);
    expect(listChoicesDropped({ ...agent, was: "tester" })).toEqual(["checker", "tester"]);
    expect(listChoicesDropped({ ...agent, kind: "skill" })).toEqual([]);
  });

  it("keeps the effort when the new model has it, else goes back to Default", () => {
    expect(effortAfter(CATALOG, "codex/gpt-6.1-sol", "high")).toBe("high");
    expect(effortAfter(CATALOG, "codex/gpt-6-mini", "high")).toBeNull();
    expect(effortAfter(CATALOG, null, "high")).toBeNull();
  });
});

describe("a row of a list", () => {
  it("offers Edit and Delete for the person's and Octet's own, nothing for a project's", () => {
    expect(rowOffers("built-in")).toEqual({ edit: true, remove: true, tooltip: null });
    expect(rowOffers("user")).toEqual({ edit: true, remove: true, tooltip: null });
    expect(rowOffers("project")).toEqual({ edit: false, remove: false, tooltip: PROJECT_OWN });
    expect(PROJECT_OWN).toBe("This one belongs to the project. Change its file there.");
  });

  it("says where it comes from; one of Octet's own stays Built in once changed", () => {
    expect(sourceTag("built-in")).toBe("Built in");
    expect(sourceTag("user")).toBe("Yours");
    expect(sourceTag("user", true)).toBe("Built in");
    expect(sourceTag("project")).toBe("From this project");
    // The engine says `builtin` for a project's own of a name Octet ships: still the project's.
    expect(sourceTag("project", true)).toBe("From this project");
    expect(sourceTag(undefined)).toBeNull();
    expect(descriptionLabel("skill")).toBe("When to use it");
    expect(descriptionLabel("agent")).toBe("Description");
  });

  it("knows the removed ones of its kind from the settings", () => {
    const settings = { removed_builtins: { agents: ["explorer"] } } as unknown as Settings;
    expect(removedOf(settings, "agent")).toEqual(["explorer"]);
    expect(removedOf(settings, "skill")).toEqual([]);
    expect(removedOf(null, "command")).toEqual([]);
    // The same empty list each time: the page reads it from the store on every change (a new one each time loops).
    expect(removedOf(null, "command")).toBe(removedOf(settings, "skill"));
  });

  it("names no folder or file, but that a project can carry its own", () => {
    for (const line of Object.values(PROJECT_CARRIES)) expect(line).toMatch(/^A project can carry \w+ of its own in its \.octet folder\.$/);
  });
});

describe("the questions", () => {
  it("asks before one goes, and says one of Octet's own can come back", () => {
    expect(deleteQuestion("skill", "plain-words", false)).toEqual({
      title: 'Delete the skill "plain-words"?',
      body: GONE_FOR_GOOD,
      yes: "Delete",
      destroys: true,
    });
    expect(deleteQuestion("agent", "explorer", true)).toEqual({
      title: 'Delete the agent "explorer"?',
      body: CAME_WITH_OCTET,
      yes: "Delete",
      destroys: true,
    });
    expect(CAME_WITH_OCTET).toBe("It came with Octet. You can bring it back here later.");
    expect(GONE_FOR_GOOD).toBe("It cannot be brought back.");
    expect(deleteQuestion("command", "init", true).title).toBe('Delete the command "init"?');
  });

  it("asks before a changed one goes back to Octet's own", () => {
    expect(restoreQuestion("skill", "plan")).toEqual({
      title: `Go back to Octet's own skill "plan"?`,
      body: CHANGES_LOST,
      yes: "Go back",
      destroys: true,
    });
    expect(CHANGES_LOST).toBe("Your changes to it are lost.");
  });
});

describe("an agent's file-match patterns", () => {
  it("cleans and formats paths while returning one stable empty list when absent", () => {
    expect(agentPaths(undefined)).toEqual([]);
    expect(agentPaths([])).toBe(agentPaths(undefined));
    expect(agentPaths(["  ", ""])).toBe(agentPaths(undefined));
    expect(agentPaths([" apps/desktop/src/** ", "", "*.tsx"])).toEqual(["apps/desktop/src/**", "*.tsx"]);
    expect(formatAgentPaths(["apps/desktop/src/**", "*.tsx"])).toBe("apps/desktop/src/**, *.tsx");
    expect(formatAgentPaths(undefined)).toBe("");
    expect(FILE_PATTERNS_LABEL).toBe("Applies to files");
    expect(FILE_PATTERNS_NOTE).toContain("Kept as written");
  });
});
