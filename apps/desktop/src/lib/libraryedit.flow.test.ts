// Changing, removing and adding agents, skills and commands in Settings, as
// the page does it against the stand-in engine (capability `library_edit`):
// one of Octet's own changed is "Changed" and goes back to Octet's own; one
// deleted after the question is gone and comes back with "Bring back the ones
// Octet came with"; a new agent keeps its model; a project's own is offered
// nothing; an engine without the capability shows the lists as before.

import { beforeEach, describe, expect, it, vi } from "vitest";

import type { Request } from "./types";

vi.setConfig({ testTimeout: 20_000 });

type Store = typeof import("./store");
type Edit = typeof import("./libraryedit");

const tick = (ms = 0) => new Promise<void>((resolve) => setTimeout(resolve, ms));

async function until(what: () => boolean, why: string): Promise<void> {
  for (let waited = 0; waited < 5000; waited += 20) {
    if (what()) return;
    await tick(20);
  }
  throw new Error(`Waited in vain: ${why}`);
}

const pretend = () => (globalThis as unknown as { octetMock: { without: (name: string | null) => void } }).octetMock;

/** Every request the page made. */
let asked: Request[];
/** The questions the person was asked in Octet's dialog, in order: the title, and what is lost under it. */
let questions: string[];
/** The answers the person gives, in order (none left: no). */
let answers: boolean[];

const SHOP = "C:\\Users\\sam\\Projects\\shop-site";

async function open(without: string | null = null): Promise<{ store: Store; edit: Edit }> {
  vi.resetModules();
  await import("./mock");
  const bridge = await import("./bridge");
  const api = await bridge.backend();
  if (without !== null) pretend().without(without);
  const request = api.request.bind(api);
  api.request = (req, machine) => {
    asked.push(req);
    return request(req, machine);
  };
  const store = await import("./store");
  const edit = await import("./libraryedit");
  // The person answers each question Octet's own dialog shows (no sound, no system box).
  const answered = new Set<number>();
  store.subscribeStore(() => {
    const shown = store.getState().asking;
    if (shown === null || answered.has(shown.id)) return;
    answered.add(shown.id);
    questions.push([shown.title, shown.body].filter(Boolean).join("\n"));
    const yes = answers.shift() ?? false;
    queueMicrotask(() => store.answerQuestion(shown.id, { yes, checked: false }));
  });
  await store.start();
  await until(() => store.getState().phase === "ready", "the page never was ready");
  await until(() => store.getState().capabilities !== null, "the engine never said what it can do");
  return { store, edit };
}

const sent = (key: string) => asked.filter((req) => typeof req === "object" && key in req);

beforeEach(() => {
  asked = [];
  questions = [];
  answers = [];
  vi.stubGlobal("location", { search: "" });
  vi.stubGlobal("window", {});
  vi.stubGlobal("document", { hidden: true, querySelector: () => null });
  vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => undefined, removeItem: () => undefined });
});

describe("one of Octet's own, changed", () => {
  it("is saved as the person's, shows Changed, and goes back to Octet's own after the question", async () => {
    const { store, edit } = await open();
    expect(store.can(store.getState(), edit.LIBRARY_EDIT)).toBe(true);

    const read = await store.readLibraryItem("skill", "plan", null);
    expect(read).toMatchObject({ kind: "skill", name: "plan", source: "built-in", builtin: true, changed: false });
    const rev = store.getState().libraryRev;

    // Its instructions changed, its name kept: no `was`.
    const draft = { ...edit.draftOf(read), body: "Write the plan as a numbered list, then wait." };
    const saved = await store.saveLibraryItem(edit.saveRequest(draft, "plan"));
    expect(saved).toMatchObject({ item: { name: "plan", builtin: true, changed: true, body: draft.body } });
    expect(sent("library_save").at(-1)).toEqual({
      library_save: { kind: "skill", name: "plan", description: read.description, body: draft.body },
    });
    // The lists are fetched again.
    expect(store.getState().libraryRev).toBe(rev + 1);
    const plan = (await store.loadSkills(null))!.find((skill) => skill.name === "plan")!;
    expect(plan).toMatchObject({ builtin: true, changed: true });
    expect(edit.sourceTag(plan.source, plan.builtin)).toBe("Built in");

    // "Back to Octet's own": asked first; no keeps it.
    expect(await store.restoreLibraryAsking("skill", "plan")).toBe(false);
    expect(questions).toEqual(['Go back to Octet\'s own skill "plan"?\nYour changes to it are lost.']);
    expect(sent("library_restore")).toEqual([]);
    answers = [true];
    expect(await store.restoreLibraryAsking("skill", "plan")).toBe(true);
    expect(sent("library_restore")).toEqual([{ library_restore: { kind: "skill", name: "plan" } }]);
    const back = (await store.loadSkills(null))!.find((skill) => skill.name === "plan")!;
    expect(back.changed).toBeUndefined();
    expect((await store.readLibraryItem("skill", "plan", null)).body).toBe(read.body);
  });
});

describe("deleting", () => {
  it("asks, removes one of Octet's own for good, and brings it back with the list's link", async () => {
    const { store, edit } = await open();
    const names = async () => (await store.loadAgents(null)).map((agent) => agent.name);
    expect(await names()).toContain("explorer");

    // No: nothing is sent.
    expect(await store.deleteLibraryAsking("agent", "explorer", true)).toBe(false);
    expect(questions).toEqual(['Delete the agent "explorer"?\nIt came with Octet. You can bring it back here later.']);
    expect(sent("library_delete")).toEqual([]);

    answers = [true];
    expect(await store.deleteLibraryAsking("agent", "explorer", true)).toBe(true);
    expect(await names()).not.toContain("explorer");
    // The settings keep it, so the list ends with the link to bring it back.
    expect(edit.removedOf(store.getState().settings, "agent")).toEqual(["explorer"]);

    expect(await store.restoreLibrary("agent")).toBe(true);
    expect(sent("library_restore").at(-1)).toEqual({ library_restore: { kind: "agent" } });
    expect(await names()).toContain("explorer");
    expect(edit.removedOf(store.getState().settings, "agent")).toEqual([]);
  });

  it("takes a command of the person's own out of the /name list the message box keeps", async () => {
    const { store } = await open();
    await store.loadCommands(null);
    const slash = () => (store.getState().commands[store.projectKey(null)] ?? []).map((command) => command.name);
    expect(slash()).toContain("standup");
    answers = [true];
    expect(await store.deleteLibraryAsking("command", "standup", false)).toBe(true);
    expect(questions).toEqual(['Delete the command "standup"?\nIt cannot be brought back.']);
    expect(slash()).not.toContain("standup");
    // Not one of Octet's own: nothing to bring back.
    expect(store.getState().settings?.removed_builtins).toBeUndefined();
  });
});

describe("a new agent", () => {
  it("is saved with its model, effort and whether it may change files, and can be renamed", async () => {
    const { store, edit } = await open();
    const agents = await store.loadAgents(null);
    const draft = {
      ...edit.emptyDraft("agent"),
      name: "tester",
      description: "Runs the tests and says what failed",
      body: "Run the project's tests. Say which failed and why.",
      agent: { model: "codex/gpt-6.1-sol", effort: "high", read_only: false },
    };
    expect(edit.draftProblem(draft, agents.map((agent) => agent.name), null)).toBeNull();
    // A name another agent has is refused before anything is sent.
    expect(edit.draftProblem({ ...draft, name: "explorer" }, agents.map((agent) => agent.name), null)).toBe(
      "Another agent already has this name.",
    );

    const saved = await store.saveLibraryItem(edit.saveRequest(draft, null));
    expect(sent("library_save").at(-1)).toMatchObject({ library_save: { name: "tester", new: true } });
    expect(saved).toMatchObject({ item: { name: "tester", source: "user", builtin: false, changed: false } });
    expect((await store.loadAgents(null)).find((agent) => agent.name === "tester")).toMatchObject({
      model: "codex/gpt-6.1-sol",
      effort: "high",
      read_only: false,
      source: "user",
    });

    const renamed = await store.saveLibraryItem(edit.saveRequest({ ...draft, name: "checker" }, "tester"));
    expect(sent("library_save").at(-1)).toMatchObject({ library_save: { name: "checker", was: "tester" } });
    expect(renamed).toMatchObject({ item: { name: "checker" } });
    const names = (await store.loadAgents(null)).map((agent) => agent.name);
    expect(names).toContain("checker");
    expect(names).not.toContain("tester");

    // The engine's refusal is said beside the buttons.
    const refused = await store.saveLibraryItem({ kind: "agent", name: "Bad Name", description: "x", body: "x" });
    expect(refused).toEqual({ problem: edit.NAME_RULE });
  });
});

describe("a new one under a name that is had", () => {
  it("is refused by the engine, said beside the buttons, and writes over nothing", async () => {
    const { store, edit } = await open();
    const before = await store.readLibraryItem("agent", "explorer", null);
    const draft = { ...edit.emptyDraft("agent"), name: "explorer", description: "Another explorer", body: "Look elsewhere." };
    // Sent as new (as if the page's own check had missed it, say a list not yet fetched again).
    const refused = await store.saveLibraryItem(edit.saveRequest(draft, null));
    expect(sent("library_save").at(-1)).toMatchObject({ library_save: { name: "explorer", new: true } });
    expect(refused).toEqual({ problem: "Another agent already has this name." });
    expect(await store.readLibraryItem("agent", "explorer", null)).toEqual(before);

    // The same for a skill and a command, each against its own kind.
    const skill = { kind: "skill" as const, name: "plan", description: "When", body: "Do." };
    expect(await store.saveLibraryItem(edit.saveRequest(skill, null))).toEqual({ problem: "Another skill already has this name." });
    const command = { kind: "command" as const, name: "standup", description: "", body: "Say." };
    expect(await store.saveLibraryItem(edit.saveRequest(command, null))).toEqual({ problem: "Another command already has this name." });
  });
});

describe("an agent's model", () => {
  it("is one on screen: the list's choice shows in the editor, and a save writes the model into the agent and lets go of the choice", async () => {
    const { store, edit } = await open();
    const listChoice = store.getState().settings!.agent_models["code-reviewer"];
    expect(listChoice).toBeTruthy();
    const listed = (await store.loadAgents(null)).find((agent) => agent.name === "code-reviewer")!;
    // The row shows the list's choice …
    expect(edit.modelInForce(store.getState().settings!.agent_models[listed.name], listed.model)).toBe(listChoice);
    // … and the editor opens on it.
    const read = await store.readLibraryItem("agent", "code-reviewer", null);
    const draft = edit.draftOf(read, listChoice);
    expect(draft.agent?.model).toBe(listChoice);

    const catalog = store.getState().catalog;
    const other = catalog.flatMap((provider) => provider.models.map((model) => `${provider.provider}/${model.id}`)).find((choice) => choice !== listChoice)!;
    const saved = await store.saveLibraryItem(edit.saveRequest({ ...draft, agent: { ...draft.agent!, model: other, effort: null } }, "code-reviewer"));
    expect(saved).toMatchObject({ item: { name: "code-reviewer", changed: true, agent: { model: other } } });

    // The list's choice is gone, here and in the engine's settings; the row shows the saved model.
    expect(store.getState().settings!.agent_models).not.toHaveProperty("code-reviewer");
    const told = sent("set_settings").at(-1) as { set_settings: { settings: { agent_models: Record<string, string> } } };
    expect(told.set_settings.settings.agent_models).not.toHaveProperty("code-reviewer");
    const after = (await store.loadAgents(null)).find((agent) => agent.name === "code-reviewer")!;
    expect(after.model).toBe(other);
    expect(after.model_setting ?? null).toBeNull();
    expect(edit.modelInForce(store.getState().settings!.agent_models[after.name], after.model)).toBe(other);
  });

  it("goes with a rename, and Same as the thread saves no model", async () => {
    const { store, edit } = await open();
    store.changeSettings({ agent_models: { ...store.getState().settings!.agent_models, debugger: "profile/coder" } });
    const read = await store.readLibraryItem("agent", "debugger", null);
    const draft = edit.draftOf(read, "profile/coder");
    const saved = await store.saveLibraryItem(
      edit.saveRequest({ ...draft, name: "fixer", agent: { ...draft.agent!, model: null, effort: null } }, "debugger"),
    );
    expect(saved).toMatchObject({ item: { name: "fixer", agent: { model: null } } });
    const models = store.getState().settings!.agent_models;
    expect(models).not.toHaveProperty("debugger");
    expect(models).not.toHaveProperty("fixer");
    // The row's choice for another agent stays.
    expect(models["code-reviewer"]).toBeTruthy();
  });

  it("is chosen in the row through the list, without changing the agent itself", async () => {
    const { store, edit } = await open();
    const explorer = (await store.loadAgents(null)).find((agent) => agent.name === "explorer")!;
    const choice = edit.listChoiceAfter(explorer.model, "profile/coder");
    expect(choice).toBe("profile/coder");
    store.changeSettings({ agent_models: { ...store.getState().settings!.agent_models, explorer: choice! } });
    await until(() => sent("set_settings").length > 0, "the row's choice was never sent");
    const after = (await store.loadAgents(null)).find((agent) => agent.name === "explorer")!;
    expect(after).toMatchObject({ model_setting: "profile/coder", model: explorer.model });
    expect(after.changed).toBeUndefined();
    expect(sent("library_save")).toEqual([]);
  });
});

describe("a project's own", () => {
  it("is listed as the project's, and offered no Edit or Delete", async () => {
    const { store, edit } = await open();
    const skill = (await store.loadSkills(SHOP))!.find((entry) => entry.name === "release-notes")!;
    expect(skill.source).toBe("project");
    expect(edit.rowOffers(skill.source)).toEqual({ edit: false, remove: false, tooltip: edit.PROJECT_OWN });
    const agent = (await store.loadAgents(SHOP)).find((entry) => entry.name === "shop-tester")!;
    expect(agent.source).toBe("project");
  });

  it("is refused by the engine itself, as the project on screen is sent with Delete, in the engine's own words", async () => {
    const { store } = await open();
    answers = [true];
    expect(await store.deleteLibraryAsking("skill", "release-notes", false, SHOP)).toBe(false);
    expect(sent("library_delete")).toEqual([{ library_delete: { kind: "skill", name: "release-notes", project: SHOP } }]);
    // Whatever the engine's sentence, the person reads it.
    expect(store.getState().toasts.at(-1)).toMatchObject({
      kind: "error",
      title: "The skill was not deleted",
      text: "This one belongs to the project: remove its file there.",
    });
    expect((await store.loadSkills(SHOP))!.map((entry) => entry.name)).toContain("release-notes");

    // Without a project on screen the project is left out of the request.
    answers = [true];
    expect(await store.deleteLibraryAsking("skill", "tdd", true)).toBe(true);
    expect(sent("library_delete").at(-1)).toEqual({ library_delete: { kind: "skill", name: "tdd" } });
    // A name nobody has: the engine's sentence again.
    expect(await store.deleteLibraryItem("command", "nothing-here")).toBe(false);
    expect(store.getState().toasts.at(-1)?.text).toBe('There is no command called "nothing-here".');
  });
});

describe("the rows' controls, as drawn", () => {
  it("are Edit and Delete for Octet's and the person's own, none for a project's; New … carries its search target", async () => {
    await open();
    vi.stubGlobal("self", globalThis);
    const React = await import("react");
    const { renderToString } = await import("react-dom/server");
    const { LibraryButtons, NewButton } = await import("../components/LibraryEditor");
    const { SKILLS } = await import("./settingstexts");
    const draw = (source: string) =>
      renderToString(React.createElement(LibraryButtons, { kind: "skill", name: "plan", source, builtin: source === "built-in", project: null, onEdit: () => undefined }));
    for (const source of ["built-in", "user"]) {
      expect(draw(source)).toMatch(/aria-label="Edit"/);
      expect(draw(source)).toMatch(/aria-label="Delete"/);
    }
    expect(draw("project")).toBe("");
    const button = renderToString(React.createElement(NewButton, { text: SKILLS.newSkill, onClick: () => undefined }));
    expect(button).toMatch(/id="setting-skills-newSkill"/);
    expect(button).toMatch(/New skill/);
  });
});

describe("an engine without library_edit", () => {
  it("lists as before: no flags, and nothing can be read for an editor", async () => {
    const { store, edit } = await open("library_edit");
    await until(() => !store.can(store.getState(), edit.LIBRARY_EDIT) && store.getState().phase === "ready", "the capability never went");
    const plan = (await store.loadSkills(null))!.find((skill) => skill.name === "plan")!;
    expect(plan).not.toHaveProperty("builtin");
    expect(plan.source).toBe("built-in");
    await expect(store.readLibraryItem("skill", "plan", null)).rejects.toThrow();
  });
});
