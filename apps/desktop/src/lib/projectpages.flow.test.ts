// The projects as the page keeps them against the stand-in engine (capability
// `project_pages`): asked for at the start, named everywhere by the one name,
// renamed and reset, pinned (their group moves up in the list), removed after
// Octet's question (at once, and back with the engine's sentence when it
// refuses), a folder that is gone not chosen for a new thread and removable
// from the picker; and an engine without the capability shows none of it.

import { beforeEach, describe, expect, it, vi } from "vitest";

import type { Asked } from "./confirm";
import { groupThreads } from "./library";
import {
  FILES_CHECK,
  FILES_KEPT,
  pickerOrder,
  pinKey,
  pinnedGroupsFirst,
  PROJECT_FILES,
  projectIn,
  projectMenu,
  projectName,
  removeAbout,
} from "./projectpages";
import type { Request } from "./types";

type Store = typeof import("./store");
type Switches = { without: (name: string | null) => void; filesKept: (on?: boolean) => void };

const SHOP = "C:\\Users\\sam\\Projects\\shop-site";
const API = "C:\\Users\\sam\\Projects\\billing-api";
const GONE = "C:\\Users\\sam\\Projects\\old-landing-page";
const BEING_REMOVED = "This project is being removed.";

const tick = (ms = 0) => new Promise<void>((resolve) => setTimeout(resolve, ms));

async function until(what: () => boolean, why: string): Promise<void> {
  for (let waited = 0; waited < 5000; waited += 10) {
    if (what()) return;
    await tick(10);
  }
  throw new Error(`Waited in vain: ${why}`);
}

const pretend = () => (globalThis as unknown as { octetMock: Switches }).octetMock;

/** Every request the page made. */
let asked: Request[];
/** The computer each was for (`null`: this one). */
let askedOf: (string | null)[];
/** The questions as they stood when the person answered them. */
let questions: Asked[];
/** What the person answers, in order (`"ticked"`: yes, with the question's tick box ticked). */
let answers: (boolean | "ticked")[];
/** Requests of these kinds are refused with the engine's sentence. */
let refused: Map<string, string>;
/** Requests held back until the test lets them go, by their key. */
let held: Map<string, Promise<void>>;

function hold(key: string): () => void {
  let go = () => undefined as void;
  held.set(key, new Promise<void>((resolve) => (go = resolve)));
  return () => {
    held.delete(key);
    go();
  };
}

async function open(without: string | null = null): Promise<Store> {
  vi.resetModules();
  await import("./mock");
  const bridge = await import("./bridge");
  const api = await bridge.backend();
  if (without !== null) pretend().without(without);
  const request = api.request.bind(api);
  api.request = async (req, machine) => {
    asked.push(req);
    askedOf.push(machine ?? null);
    const key = typeof req === "object" ? Object.keys(req)[0] : req;
    const wait = key === undefined ? undefined : held.get(key);
    if (wait !== undefined) await wait;
    const refusal = key === undefined ? undefined : refused.get(key);
    if (refusal !== undefined) throw new Error(refusal);
    return request(req, machine);
  };
  const store = await import("./store");
  const seen = new Set<number>();
  store.subscribeStore(() => {
    const shown = store.getState().asking;
    if (shown === null || seen.has(shown.id) || answers.length === 0) return;
    seen.add(shown.id);
    const given = answers.shift()!;
    questions.push(shown);
    queueMicrotask(() => store.answerQuestion(shown.id, { yes: given !== false, checked: given === "ticked" }));
  });
  await store.start();
  await until(() => store.getState().phase === "ready" && "t1" in store.getState().threads, "the page never was ready");
  await until(() => store.getState().capabilities !== null, "the engine never said what it can do");
  return store;
}

const kinds = (key: string, machine: string | null | undefined = undefined) =>
  asked.filter((req, at) => typeof req === "object" && key in req && (machine === undefined || askedOf[at] === machine));
const listOf = (store: Store) => store.projectsOn(store.getState(), null) ?? [];
const shopThreads = (store: Store) => store.projectThreads(store.getState(), SHOP, null).live.map((thread) => thread.meta.id);

beforeEach(() => {
  asked = [];
  askedOf = [];
  questions = [];
  answers = [];
  refused = new Map();
  held = new Map();
  vi.stubGlobal("location", { search: "" });
  vi.stubGlobal("window", {});
  vi.stubGlobal("document", { hidden: true });
  vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => undefined, removeItem: () => undefined });
});

describe("the projects", () => {
  it("are asked for at the start and joined with the threads' folders; a recorded project keeps its name", async () => {
    const store = await open();
    await until(() => store.getState().projectLists[""] !== undefined, "the projects were never asked for");
    expect(kinds("project_list").length).toBeGreaterThan(0);
    const list = listOf(store);
    expect(list.map((entry) => entry.dir)).toEqual(expect.arrayContaining([SHOP, API, GONE]));
    expect(store.projectNameOf(store.getState(), GONE)).toBe("Spring sale page");
    expect(store.projectNameOf(store.getState(), SHOP)).toBe("shop-site");
    expect(store.projectGone(store.getState(), GONE)).toBe(true);
    expect(store.projectGone(store.getState(), SHOP)).toBe(false);
  });

  it("are renamed (the name shows everywhere at once) and reset by an empty name", async () => {
    const store = await open();
    await until(() => store.getState().projectLists[""] !== undefined, "no projects");
    const saving = store.renameProject(SHOP, null, "  Shop front  ");
    // At once, before the engine has answered.
    expect(store.projectNameOf(store.getState(), SHOP)).toBe("Shop front");
    expect(await saving).toBe(true);
    expect(kinds("project_set").at(-1)).toEqual({ project_set: { dir: SHOP, name: "Shop front" } });
    expect(store.projectNameOf(store.getState(), "c:/users/sam/projects/shop-site")).toBe("Shop front");
    // The order follows the name shown.
    expect(listOf(store).map((entry) => projectName(entry))[0]).toBe("billing-api");
    expect(await store.renameProject(SHOP, null, "")).toBe(true);
    expect(kinds("project_set").at(-1)).toEqual({ project_set: { dir: SHOP, name: "" } });
    expect(store.projectNameOf(store.getState(), SHOP)).toBe("shop-site");
  });

  it("come back as they were, with the engine's sentence, when a change is refused", async () => {
    const store = await open();
    await until(() => store.getState().projectLists[""] !== undefined, "no projects");
    refused.set("project_set", BEING_REMOVED);
    expect(await store.renameProject(API, null, "Billing")).toBe(false);
    expect(store.projectNameOf(store.getState(), API)).toBe("billing-api");
    expect(store.getState().toasts.at(-1)).toMatchObject({ kind: "error", text: BEING_REMOVED });
  });

  it("pinned, put their group first in the list (and first in the pickers)", async () => {
    const store = await open();
    await until(() => store.getState().projectLists[""] !== undefined, "no projects");
    const order = () => {
      const pins = new Set(store.pinnedKeys(store.getState()).split("\t"));
      const live = Object.fromEntries(Object.entries(store.getState().threads).filter(([, thread]) => !thread.meta.archived));
      return pinnedGroupsFirst(groupThreads(live).groups, (group) => pins.has(pinKey(null, group.project))).map((group) => group.project);
    };
    const last = order().filter((dir) => dir !== "").at(-1)!;
    expect(await store.pinProject(last, null, true)).toBe(true);
    expect(kinds("project_set").at(-1)).toEqual({ project_set: { dir: last, pinned: true } });
    expect(order()[0]).toBe(last);
    expect(pickerOrder(listOf(store))[0]?.dir).toBe(last);
    expect(await store.pinProject(last, null, false)).toBe(true);
    expect(order()[0]).not.toBe(last);
  });

  it("is removed after Octet's question: at once, with its threads, and the engine is asked behind that", async () => {
    // (An engine that cannot delete a project's files asks as before.)
    const store = await open(PROJECT_FILES);
    await until(() => store.getState().projectLists[""] !== undefined, "no projects");
    const threads = shopThreads(store);
    expect(threads.length).toBeGreaterThan(0);
    answers = [true];
    const go = hold("project_remove");
    const done = store.askToRemoveProject(SHOP, null);
    await until(() => kinds("project_remove").length > 0, "the engine was never asked");
    expect(questions[0]).toMatchObject({ title: "Remove shop-site?", yes: "Remove project", destroys: true });
    expect(questions[0]?.body).toMatch(/^Its \d+ threads are deleted from Octet\. The folder and its files are not touched\.$/);
    // Gone from every list before the engine has answered.
    for (const id of threads) expect(store.getState().threads[id]).toBeUndefined();
    expect(listOf(store).some((entry) => entry.dir === SHOP)).toBe(false);
    go();
    expect(await done).toBe(true);
    expect(listOf(store).some((entry) => entry.dir === SHOP)).toBe(false);
    expect(store.getState().removingProjects).toEqual({});
  });

  it("is offered with its folder and files when its engine can delete them; ticked, the files go too", async () => {
    const store = await open();
    await until(() => store.getState().projectLists[""] !== undefined, "no projects");
    expect(listOf(store).find((entry) => entry.dir === SHOP)?.files_removable).toBe(true);
    // A folder that is gone: never.
    expect(listOf(store).find((entry) => entry.dir === GONE)?.exists).toBe(false);
    expect(listOf(store).find((entry) => entry.dir === GONE)?.files_removable).toBeUndefined();
    answers = ["ticked"];
    expect(await store.askToRemoveProject(SHOP, null)).toBe(true);
    expect(questions[0]?.body).toMatch(/^Its \d+ threads are deleted from Octet\. The folder and its files stay unless you tick the box below\.$/);
    expect(questions[0]?.check).toEqual({
      label: FILES_CHECK,
      note: `${SHOP} on this computer is deleted for good. This cannot be undone: anything in it that is not saved somewhere else is lost.`,
    });
    expect(kinds("project_remove")).toEqual([{ project_remove: { dir: SHOP, files: true } }]);
    expect(listOf(store).some((entry) => entry.dir === SHOP)).toBe(false);
  });

  it("says on its page that the files may go only when the tick box is offered", async () => {
    const store = await open();
    await until(() => store.getState().projectLists[""] !== undefined, "no projects");
    const about = (dir: string) => removeAbout(store.filesCanGo(store.getState(), projectIn(listOf(store), dir), null));
    expect(about(SHOP)).toBe("Deletes the project entry and its threads. You are asked whether its folder and files are deleted too.");
    expect(about(GONE)).toBe("Deletes the project entry and its threads. Files on disk are not touched.");
    // The page and the question agree: the tick box is there too.
    answers = [false];
    expect(await store.askToRemoveProject(SHOP, null)).toBe(false);
    expect(questions[0]?.check?.label).toBe(FILES_CHECK);
  });

  it("says the files are not touched when its engine cannot delete them", async () => {
    const store = await open(PROJECT_FILES);
    await until(() => store.getState().projectLists[""] !== undefined, "no projects");
    const shop = projectIn(listOf(store), SHOP);
    expect(store.filesCanGo(store.getState(), shop, null)).toBe(false);
    expect(removeAbout(store.filesCanGo(store.getState(), shop, null))).toBe(
      "Deletes the project entry and its threads. Files on disk are not touched.",
    );
    answers = [false];
    expect(await store.askToRemoveProject(SHOP, null)).toBe(false);
    expect(questions[0]?.check).toBeUndefined();
  });

  it("left unticked, sends no word of the files", async () => {
    const store = await open();
    await until(() => store.getState().projectLists[""] !== undefined, "no projects");
    answers = [true];
    expect(await store.askToRemoveProject(SHOP, null)).toBe(true);
    expect(questions[0]?.check?.label).toBe(FILES_CHECK);
    const sent = kinds("project_remove");
    expect(sent).toEqual([{ project_remove: { dir: SHOP } }]);
    expect("files" in (sent[0] as { project_remove: object }).project_remove).toBe(false);
  });

  it("whose folder could not be deleted is listed again with the engine's sentence, its threads staying gone", async () => {
    const store = await open();
    await until(() => store.getState().projectLists[""] !== undefined, "no projects");
    const threads = shopThreads(store);
    expect(threads.length).toBeGreaterThan(0);
    pretend().filesKept(true);
    expect(await store.removeProject(SHOP, null, true)).toBe(true);
    expect(kinds("project_remove").at(-1)).toEqual({ project_remove: { dir: SHOP, files: true } });
    await until(() => store.getState().toasts.some((toast) => toast.title === FILES_KEPT), "no notice of the kept folder");
    const notice = store.getState().toasts.find((toast) => toast.title === FILES_KEPT)!;
    expect(notice.kind).toBe("error");
    expect(notice.text).toMatch(/^Octet could not delete all of .*shop-site: .* The project is still listed, so you can try again\.$/);
    // The project is in the list again; its threads are not.
    await until(() => listOf(store).some((entry) => entry.dir === SHOP), "the project was not listed again");
    await tick(50);
    for (const id of threads) expect(store.getState().threads[id]).toBeUndefined();
    expect(shopThreads(store)).toEqual([]);
    expect(store.getState().removingProjects).toEqual({});
  });

  it("asks nothing of the engine when the question is answered no", async () => {
    const store = await open();
    await until(() => store.getState().projectLists[""] !== undefined, "no projects");
    answers = [false];
    expect(await store.askToRemoveProject(API, null)).toBe(false);
    expect(kinds("project_remove")).toEqual([]);
    expect(listOf(store).some((entry) => entry.dir === API)).toBe(true);
  });

  it("comes back with its threads, and the engine's sentence, when the removal is refused", async () => {
    const store = await open();
    await until(() => store.getState().projectLists[""] !== undefined, "no projects");
    const threads = shopThreads(store);
    refused.set("project_remove", BEING_REMOVED);
    expect(await store.removeProject(SHOP, null)).toBe(false);
    for (const id of threads) expect(store.getState().threads[id]).toBeDefined();
    expect(listOf(store).some((entry) => entry.dir === SHOP)).toBe(true);
    expect(store.getState().toasts.at(-1)).toMatchObject({ kind: "error", text: BEING_REMOVED, title: store.NOT_REMOVED });
    expect(store.getState().removingProjects).toEqual({});
  });

  it("whose folder is gone is not offered for a new thread, comes last in a picker, and can be removed from there", async () => {
    const store = await open();
    await until(() => store.getState().projectLists[""] !== undefined, "no projects");
    const gone = listOf(store).find((entry) => entry.dir === GONE)!;
    expect(projectMenu({ exists: gone.exists, starts: true, opens: true, change: true }, "Win32").map((entry) => entry.id)).toEqual([
      "project-settings",
      "remove-project",
    ]);
    expect(pickerOrder(listOf(store)).at(-1)?.dir).toBe(GONE);
    answers = [true];
    expect(await store.askToRemoveProject(GONE, null)).toBe(true);
    expect(questions[0]).toMatchObject({ title: "Remove Spring sale page?", body: "It leaves Octet's lists. Its folder is already gone." });
    expect(listOf(store).some((entry) => entry.dir === GONE)).toBe(false);
  });

  it("are asked for again when a thread is started in a folder the engine did not list", async () => {
    const store = await open();
    await until(() => store.getState().projectLists[""] !== undefined, "no projects");
    const before = kinds("project_list").length;
    store.chooseProject("C:\\Users\\sam\\Projects\\new-idea");
    expect(listOf(store).find((entry) => entry.dir.endsWith("new-idea"))).toMatchObject({ listed: false });
    await store.send("Start the new idea");
    await until(() => kinds("project_list").length > before, "the projects were not asked for again");
    await until(
      () => listOf(store).find((entry) => entry.dir.endsWith("new-idea"))?.listed === true,
      "the new folder never was listed",
    );
  });

  it("may be changed at the computer, not by a device that may only look", async () => {
    const store = await open();
    expect(store.changesProjects(store.getState(), null)).toBe(true);
    const look = { ...store.getState(), connect: { ...(store.getState().connect ?? {}), rights: "look" } } as ReturnType<
      Store["getState"]
    >;
    expect(store.changesProjects(look, null)).toBe(false);
  });
});

describe("an engine that keeps no projects", () => {
  it("shows none of it: no list asked for, folder names, no Project settings", async () => {
    const store = await open("project_pages");
    await tick(100);
    // (Nothing was asked of it: what an earlier page of this file still asks is not this one's.)
    expect(store.getState().projectLists).toEqual({});
    expect(store.projectsOn(store.getState(), null)).toBeNull();
    expect(store.showsProjects(store.getState(), null)).toBe(false);
    expect(store.projectNameOf(store.getState(), GONE)).toBe("old-landing-page");
    expect(store.pinnedKeys(store.getState())).toBe("");
    const actions = await import("./threadactions");
    const labels = actions
      .threadEntriesOf(store.getState(), "t1")
      .flatMap((entry) => [entry, ...(entry.children ?? [])])
      .map((entry) => entry.label);
    expect(labels).not.toContain("Project settings");
  });
  it("offers Project settings in a thread's menu when it does", async () => {
    const store = await open();
    const actions = await import("./threadactions");
    const labels = actions.threadEntriesOf(store.getState(), "t1").map((entry) => entry.label);
    expect(labels).toContain("Project settings");
  });
});
