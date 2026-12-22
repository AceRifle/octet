// The projects as the page shows them (`projectpages.ts`): the one name,
// the joined list and its order, what a row, a heading and a thread's menu
// offer, and the question before a project is removed.

import { describe, expect, it } from "vitest";

import { backStep, screens, type OnScreen } from "./back";
import { projectItems } from "./menu";
import {
  folderKey,
  headExtras,
  joinProjects,
  nameIn,
  nameToSend,
  pickerOrder,
  pinKey,
  pinnedGroupsFirst,
  projectMenu,
  projectName,
  projectOrder,
  removeAbout,
  removeQuestion,
  sameFolder,
  showInLabel,
  threadsIn,
  threadsWords,
  type Project,
  type ProjectFacts,
} from "./projectpages";
import { threadMenu, type ThreadFacts } from "./threadmenu";
import type { ThreadSnapshot } from "./types";

const SHOP = "C:\\Users\\sam\\Projects\\shop-site";
const API = "C:\\Users\\sam\\Projects\\billing-api";
const GONE = "C:\\Users\\sam\\Projects\\old-landing-page";

const project = (dir: string, more: Partial<Project> = {}): Project => ({
  dir,
  name: null,
  pinned: false,
  exists: true,
  listed: true,
  ...more,
});

const thread = (id: string, dir: string, more: Partial<ThreadSnapshot["meta"]> = {}): ThreadSnapshot =>
  ({
    meta: {
      id,
      title: id,
      project_dir: dir,
      parent: null,
      archived: false,
      created_at: "2026-11-01T10:00:00Z",
      updated_at: "2026-11-01T10:00:00Z",
      ...more,
    },
  }) as unknown as ThreadSnapshot;

describe("folders", () => {
  it("compares a Windows folder without regard to case, separators or a separator at the end", () => {
    expect(sameFolder("C:\\Users\\Sam\\Projects\\Shop-Site\\", SHOP)).toBe(true);
    expect(sameFolder("C:/Users/sam/Projects/shop-site", SHOP)).toBe(true);
    expect(sameFolder(SHOP, API)).toBe(false);
  });
  it("compares any other folder exactly, but for a separator at the end", () => {
    expect(folderKey("/home/sam/shop/")).toBe("/home/sam/shop");
    expect(sameFolder("/home/sam/Shop", "/home/sam/shop")).toBe(false);
    expect(folderKey("/")).toBe("/");
  });
});

describe("the name", () => {
  it("is the person's name for it, else its folder's", () => {
    expect(projectName({ dir: SHOP, name: "Shop" })).toBe("Shop");
    expect(projectName({ dir: SHOP, name: null })).toBe("shop-site");
    expect(projectName({ dir: SHOP })).toBe("shop-site");
    // (Only spaces is no name.)
    expect(projectName({ dir: SHOP, name: "   " })).toBe("shop-site");
  });
  it("is found in a list by its folder, else the folder's name", () => {
    const list = [project(SHOP, { name: "Shop" })];
    expect(nameIn(list, "c:/users/sam/projects/shop-site/")).toBe("Shop");
    expect(nameIn(list, API)).toBe("billing-api");
    expect(nameIn(null, SHOP)).toBe("shop-site");
  });
  it("is sent trimmed; an empty one takes the person's name away", () => {
    expect(nameToSend("  Shop  ")).toBe("Shop");
    expect(nameToSend("   ")).toBe("");
  });
});

describe("the list", () => {
  it("joins the engine's list with the folders remembered and the threads' folders, each folder once", () => {
    const joined = joinProjects(
      [
        { dir: SHOP, name: "Shop", pinned: false, exists: true },
        { dir: GONE, name: "Spring sale page", pinned: false, exists: false },
      ],
      ["c:\\users\\sam\\projects\\shop-site", "C:\\Users\\sam\\Projects\\new-idea"],
      [API, SHOP],
    );
    expect(joined.map((entry) => projectName(entry))).toEqual(["billing-api", "new-idea", "Shop", "Spring sale page"]);
    expect(joined.find((entry) => entry.dir === SHOP)).toMatchObject({ name: "Shop", listed: true });
    expect(joined.find((entry) => entry.dir === API)).toMatchObject({ listed: false, exists: true, pinned: false });
    expect(joined.find((entry) => entry.dir === GONE)?.exists).toBe(false);
  });
  it("puts the pinned first, then orders by the name shown as the engine does (by the characters' codes, case aside)", () => {
    const list = [project("C:\\b", { name: "beta" }), project("C:\\a", { name: "Alpha" }), project("C:\\z", { pinned: true }), project("C:\\u", { name: "Über" })];
    expect([...list].sort(projectOrder).map((entry) => projectName(entry))).toEqual(["z", "Alpha", "beta", "Über"]);
  });
  it("puts a folder that is gone last in a picker", () => {
    const list = [project(GONE, { exists: false, pinned: true }), project(SHOP), project(API, { pinned: true })];
    expect(pickerOrder(list).map((entry) => entry.dir)).toEqual([API, SHOP, GONE]);
  });
  it("puts the pinned projects' groups first, each part as it was, the threads without a project last", () => {
    const groups = [{ project: SHOP }, { project: API }, { project: "", noProject: true as const }, { project: GONE }];
    const pinned = new Set([pinKey(null, API), pinKey(null, GONE)]);
    expect(pinnedGroupsFirst(groups, (group) => pinned.has(pinKey(null, group.project))).map((group) => group.project)).toEqual([
      API,
      GONE,
      SHOP,
      "",
    ]);
    // A pin on another computer is not this one's.
    expect(pinKey("server", API)).not.toBe(pinKey(null, API));
  });
});

describe("a project's threads", () => {
  const threads = [
    thread("t1", SHOP, { created_at: "2026-11-01T10:00:00Z" }),
    thread("t2", "c:/users/sam/projects/shop-site", { created_at: "2026-11-03T10:00:00Z" }),
    thread("t3", SHOP, { parent: "t1" }),
    thread("t4", SHOP, { no_project: true }),
    thread("t5", API),
    thread("t6", SHOP),
  ];
  it("are its own, newest first: not a sub-agent's, not one without a project, not another computer's", () => {
    const home = { t6: "server" };
    expect(threadsIn(threads, home, null, SHOP).map((entry) => entry.meta.id)).toEqual(["t2", "t1"]);
    expect(threadsIn(threads, home, "server", SHOP).map((entry) => entry.meta.id)).toEqual(["t6"]);
  });
  it("are counted in words, nothing for none", () => {
    expect(threadsWords(0)).toBe("");
    expect(threadsWords(1)).toBe("1 thread");
    expect(threadsWords(3)).toBe("3 threads");
  });
});

describe("what is offered", () => {
  const facts = (more: Partial<ProjectFacts> = {}): ProjectFacts => ({ exists: true, starts: true, opens: true, change: true, ...more });
  const ids = (entries: { id: string }[]) => entries.map((entry) => entry.id);

  it("offers everything for a project of this computer, at the computer", () => {
    expect(projectMenu(facts(), "Win32").map((entry) => entry.label)).toEqual([
      "Project settings",
      "New thread",
      "Show in File Explorer",
      "Remove project",
    ]);
    expect(projectMenu(facts(), "Win32").at(-1)?.destructive).toBe(true);
  });
  it("offers neither a new thread nor the folder when the folder is gone", () => {
    expect(ids(projectMenu(facts({ exists: false }), "Win32"))).toEqual(["project-settings", "remove-project"]);
  });
  it("offers no folder for another computer's project, and nothing that changes it to a device that may only look", () => {
    expect(ids(projectMenu(facts({ opens: false }), "Win32"))).toEqual(["project-settings", "new-thread", "remove-project"]);
    expect(ids(projectMenu(facts({ change: false, starts: false }), "Win32"))).toEqual(["project-settings", "show-folder"]);
  });
  it("names the file manager as the computer does", () => {
    expect(showInLabel("Win32 Mozilla/5.0 (Windows NT 10.0)")).toBe("Show in File Explorer");
    expect(showInLabel("MacIntel")).toBe("Show in Finder");
    expect(showInLabel("Linux x86_64")).toBe("Show in Files");
  });
  it("adds the project's page and removing it to a heading's menu, after its own entries", () => {
    expect(headExtras(false, true)).toEqual([]);
    expect(ids(headExtras(true, false))).toEqual(["project-settings"]);
    const heading = projectItems({ project: SHOP, machine: null, starts: true, noProject: false, pages: true, change: true }, true);
    expect(ids(heading)).toEqual(["new-thread", "copy-path", "open-folder", "project-settings", "remove-project"]);
    expect(heading[3]?.separatorBefore).toBe(true);
  });
  it("offers no new thread and no folder in a heading whose folder is gone", () => {
    const heading = projectItems({ project: GONE, machine: null, starts: true, noProject: false, pages: true, change: true, missing: true }, true);
    expect(ids(heading)).toEqual(["copy-path", "project-settings", "remove-project"]);
  });
  it("leaves a heading as it was without an engine that keeps projects", () => {
    expect(ids(projectItems({ project: SHOP, machine: null, starts: true, noProject: false }, true))).toEqual([
      "new-thread",
      "copy-path",
      "open-folder",
    ]);
  });

  const threadFacts = (more: Partial<ThreadFacts> = {}): ThreadFacts => ({
    archived: false,
    topLevel: true,
    pinned: false,
    busy: false,
    change: true,
    copyRead: false,
    opens: true,
    atComputer: true,
    saving: false,
    canContinue: false,
    clears: false,
    noProject: false,
    pullRequest: false,
    branch: false,
    deletes: true,
    ...more,
  });
  it("puts Project settings in a thread's menu after More and before Archive (as T3 Code)", () => {
    const menu = ids(threadMenu(threadFacts({ projectPages: true })));
    expect(menu.indexOf("project-settings")).toBe(menu.indexOf("more") + 1);
    expect(menu.indexOf("archive")).toBe(menu.indexOf("project-settings") + 1);
    expect(ids(threadMenu(threadFacts()))).not.toContain("project-settings");
    expect(ids(threadMenu(threadFacts({ projectPages: true, noProject: true })))).not.toContain("project-settings");
  });
});

describe("removing", () => {
  it("says how many threads go, and that the files stay", () => {
    expect(removeQuestion("Shop", 3, true)).toEqual({
      title: "Remove Shop?",
      body: "Its 3 threads are deleted from Octet. The folder and its files are not touched.",
      yes: "Remove project",
      destroys: true,
    });
    expect(removeQuestion("Shop", 1, true).body).toBe("Its thread is deleted from Octet. The folder and its files are not touched.");
    expect(removeQuestion("Shop", 0, true).body).toBe("It leaves Octet's lists. The folder and its files are not touched.");
  });
  it("says the folder is gone already when it is", () => {
    expect(removeQuestion("Spring sale page", 0, false).body).toBe("It leaves Octet's lists. Its folder is already gone.");
  });
  it("offers the folder and its files in a tick box when they can go too, naming the folder and its computer", () => {
    expect(removeQuestion("Shop", 3, true, { dir: "/home/me/projects/shop", computer: "Server" })).toEqual({
      title: "Remove Shop?",
      body: "Its 3 threads are deleted from Octet. The folder and its files stay unless you tick the box below.",
      yes: "Remove project",
      destroys: true,
      check: {
        label: "Also delete the folder and its files",
        note: "/home/me/projects/shop on Server is deleted for good. This cannot be undone: anything in it that is not saved somewhere else is lost.",
      },
    });
    const here = removeQuestion("Shop", 0, true, { dir: "C:\\Users\\sam\\Projects\\shop", computer: null });
    expect(here.body).toBe("It leaves Octet's lists. The folder and its files stay unless you tick the box below.");
    expect(here.check?.note).toBe(
      "C:\\Users\\sam\\Projects\\shop on this computer is deleted for good. This cannot be undone: anything in it that is not saved somewhere else is lost.",
    );
    // Without it, the question is exactly as before.
    expect(removeQuestion("Shop", 3, true, null)).toEqual(removeQuestion("Shop", 3, true));
    expect(removeQuestion("Shop", 3, true).check).toBeUndefined();
  });
});

describe("what the project's page says of removing it", () => {
  it("says the files stay, unless its folder can go with it", () => {
    expect(removeAbout(false)).toBe("Deletes the project entry and its threads. Files on disk are not touched.");
    expect(removeAbout(true)).toBe("Deletes the project entry and its threads. You are asked whether its folder and files are deleted too.");
  });
});

describe("Back on the Projects page", () => {
  const on = (more: Partial<OnScreen>): OnScreen => ({
    narrow: false,
    view: "projects",
    threadOpen: false,
    reviewing: false,
    terminal: false,
    settingsPage: false,
    ...more,
  });
  it("goes from a project's page to the list, from the list back to the threads", () => {
    expect(screens(on({ projectPage: true })).slice(-2)).toEqual(["projects", "project-page"]);
    expect(backStep(on({ projectPage: true }), false)).toBe("projects-list");
    expect(backStep(on({}), false)).toBe("close-projects");
    expect(backStep(on({ projectPage: true }), true)).toBe("close");
  });
});
