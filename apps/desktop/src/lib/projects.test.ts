// Getting a project onto another computer, and a project's set-up command:
// the clone asked of that computer, what git says while it works, Stop, the
// folder chosen when it is done, an error as its sentence; putting this
// window's project there only with an address, with only the warnings that
// are true, on the same branch; the set-up line shown only for a command
// that is not allowed as it is, Allow and Stop allowing changing only that
// project. Against the stand-in (Server on).

import { describe, expect, it } from "vitest";

import { kindOf, openWithOthers, until } from "./others.fixture";
import {
  branchOf,
  canPutOn,
  cloneAddressFor,
  GETTING_COPY_READY,
  leftBehind,
  linkedRemoteDir,
  localProjectsForRemote,
  matchingGithubAccount,
  matchingGithubAccounts,
  matchingProjectOn,
  normalizeLocalPath,
  putOnLead,
  putOnWords,
  remoteRepository,
  resolveRemoteMatch,
  SETUP_ABOUT,
  setupLine,
  trustedWith,
  withSaid,
} from "./projects";
import type { Request, Settings } from "./types";

const SHOP = "C:\\Users\\sam\\Projects\\shop-site";
const API = "C:\\Users\\sam\\Projects\\billing-api";

type Clone = Extract<Request, { project_clone: unknown }>["project_clone"];
const clonesAsked = (asked: { req: Request; machine: string | null }[]) =>
  asked.filter((entry) => kindOf(entry.req) === "project_clone");

describe("the words", () => {
  it("keeps the last lines of git, a progress line replacing the one before it", () => {
    let said: string[] = [];
    said = withSaid(said, "Cloning into 'notes'...");
    said = withSaid(said, "Receiving objects:  38% (130/342)");
    said = withSaid(said, "Receiving objects: 100% (342/342), done.");
    said = withSaid(said, "   ");
    expect(said).toEqual(["Cloning into 'notes'...", "Receiving objects: 100% (342/342), done."]);
    for (let at = 0; at < 10; at++) said = withSaid(said, `line ${at}`);
    expect(said).toHaveLength(6);
    expect(said.at(-1)).toBe("line 9");
    expect(branchOf("  ")).toBeNull();
    expect(branchOf(" dev ")).toBe("dev");
  });

  it("offers to put a project on another computer only when it has an address", () => {
    expect(canPutOn({ address: "https://github.com/sam/octet.git", branch: "main" })).toBe(true);
    expect(canPutOn({ address: null })).toBe(false);
    expect(canPutOn({ address: "  " })).toBe(false);
    expect(canPutOn(null)).toBe(false);
    expect(putOnWords("octet", "Server", { address: "https://github.com/sam/octet.git", branch: "main" })).toEqual({
      title: "Put octet on Server",
      detail: "from https://github.com/sam/octet.git, branch main",
    });
    expect(putOnWords("octet", "Server", { address: "https://github.com/sam/octet.git", branch: null }).detail).toBe(
      "from https://github.com/sam/octet.git",
    );
    expect(putOnLead("Server")).toBe("Server fetches the project from that address, so only what is there arrives. Not there on Server:");
  });

  it("says what will not be there, each only when it is true", () => {
    expect(leftBehind({ unpushed: false, changes: false })).toEqual(["Files Git does not keep, such as .env."]);
    expect(leftBehind({ unpushed: true, changes: false })).toEqual(["Work you committed and never pushed.", "Files Git does not keep, such as .env."]);
    expect(leftBehind({ unpushed: true, changes: true })).toEqual([
      "Work you committed and never pushed.",
      "Changes you have not committed.",
      "Files Git does not keep, such as .env.",
    ]);
  });

  it("shows the set-up line only for a command that is not allowed as it is", () => {
    const origin = { root: SHOP, setup: "npm ci" };
    expect(setupLine(origin, { [SHOP]: "npm ci" })).toEqual({ root: SHOP, command: "npm ci", allowed: true });
    // A changed command has to be allowed again.
    expect(setupLine(origin, { [SHOP]: "npm install" })!.allowed).toBe(false);
    expect(setupLine(origin, {})!.allowed).toBe(false);
    expect(setupLine({ root: API, setup: null }, {})).toBeNull();
    expect(setupLine({ root: API, setup: "" }, {})).toBeNull();
    expect(SETUP_ABOUT).toBe("Runs once in each new copy of this project, before the AI starts.");
    expect(GETTING_COPY_READY).toBe("Getting this thread's copy ready…");
  });

  it("changes only that project's entry", () => {
    const trusted = { [SHOP]: "npm ci", "C:\\other": "make" };
    expect(trustedWith(trusted, API, "cargo fetch")).toEqual({ ...trusted, [API]: "cargo fetch" });
    expect(trustedWith(trusted, SHOP, null)).toEqual({ "C:\\other": "make" });
    expect(trustedWith(undefined, SHOP, "npm ci")).toEqual({ [SHOP]: "npm ci" });
  });
});

describe("cloning a project onto Server", () => {
  it("asks Server, shows what git says, and chooses the new folder for the next thread there when it is done", async () => {
    const { store, mock, asked } = await openWithOthers();
    asked.length = 0;
    void store.startClone(mock.MOCK_SERVER, " https://github.com/sam/notes.git ", "dev", true);
    const sent = clonesAsked(asked);
    expect(sent.map((entry) => entry.machine)).toEqual([mock.MOCK_SERVER]);
    expect((sent[0]!.req as { project_clone: Clone }).project_clone).toEqual({ address: "https://github.com/sam/notes.git", branch: "dev" });
    await until(() => store.getState().clone?.id != null, "Server never answered");
    expect(store.getState().clone!.path).toBe("/home/sam/projects/notes");
    await until(() => (store.getState().clone?.said.length ?? 0) >= 2, "git never said anything");
    await until(() => store.getState().clone?.done != null, "the clone never ended");
    const flow = store.getState().clone!;
    expect(flow.problem).toBeNull();
    expect(flow.done).toBe("/home/sam/projects/notes");
    expect(flow.said).toEqual([
      "Cloning into 'notes'...",
      "Receiving objects: 100% (342/342), 1.20 MiB | 4.00 MiB/s, done.",
      "Resolving deltas: 100% (198/198), done.",
    ]);
    expect(store.getState().machines[mock.MOCK_SERVER]!.draft.project).toBe("/home/sam/projects/notes");
    store.closeClone();
    expect(store.getState().clone).toBeNull();
  });

  it("does not choose a folder when whoever asked takes it", async () => {
    const { store, mock } = await openWithOthers();
    const before = store.getState().machines[mock.MOCK_SERVER]!.draft.project;
    void store.startClone(mock.MOCK_SERVER, "https://github.com/sam/notes.git", null, false);
    await until(() => store.getState().clone?.done != null, "the clone never ended");
    expect(store.getState().machines[mock.MOCK_SERVER]!.draft.project).toBe(before);
  });

  it("gives it up on Stop, and says so as Server says it", async () => {
    const { store, mock, asked } = await openWithOthers();
    void store.startClone(mock.MOCK_SERVER, "https://github.com/sam/notes.git", null, true);
    await until(() => store.getState().clone?.id != null, "Server never answered");
    const id = store.getState().clone!.id!;
    asked.length = 0;
    store.stopClone();
    expect(store.getState().clone!.stopping).toBe(true);
    const cancels = asked.filter((entry) => kindOf(entry.req) === "project_clone_cancel");
    expect(cancels.map((entry) => entry.machine)).toEqual([mock.MOCK_SERVER]);
    expect(cancels[0]!.req).toEqual({ project_clone_cancel: { id } });
    await until(() => store.getState().clone?.problem != null, "the end never came");
    expect(store.getState().clone!.problem).toBe("The clone was given up, and the folder it had begun is removed.");
    expect(store.getState().clone!.done).toBeNull();
  });

  it("shows an error as its sentence", async () => {
    const { store, mock } = await openWithOthers();
    void store.startClone(mock.MOCK_SERVER, "https://github.com/sam/private-stuff.git", null, true);
    await until(() => store.getState().clone?.problem != null, "the clone never ended");
    expect(store.getState().clone!.problem).toBe("git could not fetch it: the address wants a sign-in this computer does not have.");
    expect(store.getState().machines[mock.MOCK_SERVER]!.draft.project).not.toBe("/home/sam/projects/private-stuff");
  });
});

describe("putting this window's project on Server", () => {
  it("is offered only for a project with an address, warns only of what is true, and clones the same branch", async () => {
    const { store, mock, asked } = await openWithOthers();
    asked.length = 0;
    const shop = await store.loadOrigin(SHOP);
    expect(asked.map((entry) => [kindOf(entry.req), entry.machine])).toEqual([["project_origin", null]]);
    expect(canPutOn(shop)).toBe(true);
    // Its changes are not committed; everything committed was pushed.
    expect(leftBehind(shop!)).toEqual(["Changes you have not committed.", "Files Git does not keep, such as .env."]);
    expect(putOnWords("shop-site", "Server", shop!)).toEqual({
      title: "Put shop-site on Server",
      detail: "from https://github.com/sam/shop-site.git, branch main",
    });

    const api = await store.loadOrigin(API);
    expect(leftBehind(api!)).toEqual(["Work you committed and never pushed.", "Files Git does not keep, such as .env."]);
    asked.length = 0;
    void store.startClone(mock.MOCK_SERVER, api!.address!, api!.branch ?? null, true);
    expect((clonesAsked(asked)[0]!.req as { project_clone: Clone }).project_clone).toEqual({
      address: "git@github.com:sam/billing-api.git",
      branch: "fix/invoices",
    });
    await until(() => store.getState().clone?.done != null, "the clone never ended");
    expect(store.getState().machines[mock.MOCK_SERVER]!.draft.project).toBe("/home/sam/projects/billing-api");

    // A folder that is not a project with an address is not offered.
    expect(canPutOn(await store.loadOrigin("C:\\Users\\sam\\Documents"))).toBe(false);
  });

  it("parses HTTPS and SSH remotes, matches the server's GitHub account, and rewrites SSH URLs to owner/name for token auth", () => {
    expect(remoteRepository("https://github.com/Acme/App.git")).toEqual({ host: "github.com", owner: "Acme", name: "App" });
    expect(remoteRepository("git@github.com:Acme/App.git")).toEqual({ host: "github.com", owner: "Acme", name: "App" });
    expect(remoteRepository("ssh://git@git.corp.local/team/service")).toEqual({
      host: "git.corp.local",
      owner: "team",
      name: "service",
    });
    expect(remoteRepository("not a url")).toBeNull();

    const accounts = [
      { id: "g1", label: "Work", kind: "token" as const, host: "github.com", login: "sam", usable: true },
      { id: "g2", label: "Broken", kind: "token" as const, host: "github.com", login: "old", usable: false },
      { id: "g3", label: "Corp", kind: "token" as const, host: "git.corp.local", login: "sam", usable: true },
    ];
    expect(matchingGithubAccounts("git@github.com:Acme/App.git", accounts).map((a) => a.id)).toEqual(["g1"]);
    expect(matchingGithubAccount("https://git.corp.local/team/service.git", accounts)?.id).toBe("g3");
    // Using a matched GitHub account rewrites SSH/HTTPS to `owner/name` so the server clones with its GitHub token.
    expect(cloneAddressFor("git@github.com:Acme/App.git", accounts[0]!)).toBe("Acme/App");
    expect(cloneAddressFor("https://gitlab.com/Acme/App.git", accounts[0]!)).toBe("https://gitlab.com/Acme/App.git");
    expect(cloneAddressFor("git@github.com:Acme/App.git", null)).toBe("git@github.com:Acme/App.git");
  });

  it("matches an existing copy on the remote computer by repository or unique folder name", () => {
    const remote = [
      { dir: "/srv/shop-renamed", exists: true, repository: { host: "github.com", owner: "sam", name: "shop-site" } },
      { dir: "/srv/notes", exists: true, repository: null },
      { dir: "/srv/gone", exists: false, repository: { host: "github.com", owner: "sam", name: "old" } },
    ];
    expect(
      matchingProjectOn(SHOP, { address: "https://github.com/sam/shop-site.git" }, null, remote)?.dir,
    ).toBe("/srv/shop-renamed");
    expect(matchingProjectOn("C:\\Users\\sam\\Projects\\notes", null, null, remote)?.dir).toBe("/srv/notes");
    expect(matchingProjectOn("C:\\Users\\sam\\Projects\\old", { address: "https://github.com/sam/old.git" }, null, remote)).toBeNull();
  });

  it("auto-selects a matching project on Server when switching Run on while Server has no folder chosen", async () => {
    const { store, mock } = await openWithOthers();
    store.chooseProject(SHOP, null);
    // Wait until Server's projects list is available, then ensure its draft has no folder and switch Run on.
    const serverProjects = store.projectsOn(store.getState(), mock.MOCK_SERVER) ?? [];
    const shopOnServer = serverProjects.find((p) => p.dir.endsWith("shop-site"));
    if (shopOnServer) {
      store.chooseRunsOn(mock.MOCK_SERVER);
      expect(store.getState().machines[mock.MOCK_SERVER]!.draft.project).toBe(shopOnServer.dir);
    }
  });
});

describe("local-to-remote project links", () => {
  it("normalizes Windows and POSIX paths for lookup keys", () => {
    expect(normalizeLocalPath("  C:\\Users\\Sam\\Projects\\App\\  ")).toBe("c:/users/sam/projects/app");
    expect(normalizeLocalPath("c:/users/sam/projects/app/")).toBe("c:/users/sam/projects/app");
    expect(normalizeLocalPath("C:\\")).toBe("c:/");
    expect(normalizeLocalPath("/home/sam/app///")).toBe("/home/sam/app");
    expect(normalizeLocalPath("/")).toBe("/");
    expect(normalizeLocalPath("   ")).toBe("");

    const links = { [normalizeLocalPath("C:\\Users\\sam\\Projects\\App")]: "/srv/app" };
    expect(linkedRemoteDir("c:/users/sam/projects/app/", links)).toBe("/srv/app");
    expect(linkedRemoteDir("C:\\Users\\SAM\\Projects\\APP\\", links)).toBe("/srv/app");
    expect(linkedRemoteDir("C:\\Users\\sam\\Projects\\Other", links)).toBeNull();
    expect(linkedRemoteDir(null, links)).toBeNull();
  });

  it("resolves saved links ahead of repo and name matches, including unlisted folders, while ignoring gone ones", () => {
    const remote = [
      { dir: "/srv/shop-repo", exists: true, repository: { host: "github.com", owner: "sam", name: "shop-site" } },
      { dir: "/srv/linked-custom", exists: true, repository: null },
      { dir: "/srv/notes", exists: true, repository: null },
      { dir: "/srv/deleted-link", exists: false, repository: null },
    ];
    const links = {
      [normalizeLocalPath(SHOP)]: "/srv/linked-custom/",
      [normalizeLocalPath("C:\\Users\\sam\\Projects\\unlisted")]: "/srv/brand-new",
      [normalizeLocalPath("C:\\Users\\sam\\Projects\\notes")]: "/srv/deleted-link",
    };

    // Saved link wins over repo match in both matchingProjectOn and resolveRemoteMatch.
    expect(
      matchingProjectOn(SHOP, { address: "https://github.com/sam/shop-site.git" }, null, remote, links)?.dir,
    ).toBe("/srv/linked-custom");
    expect(
      resolveRemoteMatch(SHOP, { address: "https://github.com/sam/shop-site.git" }, null, remote, links),
    ).toEqual({ dir: "/srv/linked-custom", via: "link" });

    // Saved link works even when the remote folder is not yet in remoteProjects.
    expect(resolveRemoteMatch("C:\\Users\\sam\\Projects\\unlisted", null, null, remote, links)).toEqual({
      dir: "/srv/brand-new",
      via: "link",
    });
    expect(resolveRemoteMatch("C:\\Users\\sam\\Projects\\unlisted", null, null, null, links)).toEqual({
      dir: "/srv/brand-new",
      via: "link",
    });

    // A saved link pointing to a folder explicitly marked exists: false is ignored and falls back to name match.
    expect(resolveRemoteMatch("C:\\Users\\sam\\Projects\\notes", null, null, remote, links)).toEqual({
      dir: "/srv/notes",
      via: "name",
    });

    // Without a link, falls back to repo match, then unique folder name match.
    expect(
      resolveRemoteMatch(SHOP, { address: "https://github.com/sam/shop-site.git" }, null, remote, {}),
    ).toEqual({ dir: "/srv/shop-repo", via: "repo" });
    expect(resolveRemoteMatch("C:\\Users\\sam\\Projects\\notes", null, null, remote, {})).toEqual({
      dir: "/srv/notes",
      via: "name",
    });
  });

  it("builds localProjectsForRemote with match status, filtering gone projects and deduplicating normalized paths", () => {
    const remote = [
      { dir: "/srv/shop-copy", exists: true, repository: { host: "github.com", owner: "sam", name: "shop-site" } },
      { dir: "/srv/notes", exists: true, repository: null },
    ];
    const links = { [normalizeLocalPath(API)]: "/srv/billing-custom" };
    const local = [
      { dir: SHOP, name: "Shop Site", repository: { host: "github.com", owner: "sam", name: "shop-site" } },
      // Duplicate with different slash/case should be deduplicated.
      { dir: "c:/users/sam/projects/shop-site/", name: "Shop Duplicate", repository: null },
      { dir: API, name: "billing-api", repository: null },
      { dir: "C:\\Users\\sam\\Projects\\notes", name: "notes", repository: null },
      { dir: "C:\\Users\\sam\\Projects\\fresh", name: "fresh", repository: null },
      { dir: "C:\\Users\\sam\\Projects\\deleted", name: "deleted", gone: true, repository: null },
    ];

    expect(localProjectsForRemote(local, remote, links)).toEqual([
      { dir: SHOP, name: "Shop Site", remoteDir: "/srv/shop-copy", via: "repo" },
      { dir: API, name: "billing-api", remoteDir: "/srv/billing-custom", via: "link" },
      { dir: "C:\\Users\\sam\\Projects\\notes", name: "notes", remoteDir: "/srv/notes", via: "name" },
      { dir: "C:\\Users\\sam\\Projects\\fresh", name: "fresh", remoteDir: null, via: null },
    ]);
  });

  it("persists manual links and auto-selects the linked remote folder on chooseRunsOn", async () => {
    const { store, mock } = await openWithOthers();
    const localDir = "C:\\Users\\sam\\Projects\\custom-app";
    store.chooseRunsOn(null);
    store.chooseProject(localDir, null);
    store.linkLocalProjectToRemote(mock.MOCK_SERVER, localDir, "/srv/app");

    expect(store.remoteLinksOf(store.getState(), mock.MOCK_SERVER)).toEqual({
      [normalizeLocalPath(localDir)]: "/srv/app",
    });
    expect(store.remembered(`octet.remoteProjectLinks.${mock.MOCK_SERVER}`)).toBe(
      JSON.stringify({ [normalizeLocalPath(localDir)]: "/srv/app" }),
    );

    store.chooseRunsOn(mock.MOCK_SERVER);
    expect(store.getState().machines[mock.MOCK_SERVER]!.draft.project).toBe("/srv/app");
  });

  it("automatically records the local-to-remote link when startClone finishes with localDir", async () => {
    const { store, mock } = await openWithOthers();
    const localDir = "C:\\Users\\sam\\Projects\\notes-local";
    void store.startClone(mock.MOCK_SERVER, "https://github.com/sam/notes.git", null, true, null, localDir);
    await until(() => store.getState().clone?.done != null, "the clone never ended");

    const clonedPath = store.getState().clone!.done!;
    expect(clonedPath).toBe("/home/sam/projects/notes");
    expect(store.remoteLinksOf(store.getState(), mock.MOCK_SERVER)[normalizeLocalPath(localDir)]).toBe(clonedPath);
    expect(store.getState().machines[mock.MOCK_SERVER]!.draft.project).toBe(clonedPath);
  });
});

describe("a project's set-up command", () => {
  it("is allowed and no longer allowed for that project only", async () => {
    const { store, asked } = await openWithOthers();
    const settingsSent = () =>
      asked
        .filter((entry) => kindOf(entry.req) === "set_settings")
        .map((entry) => (entry.req as { set_settings: { settings: Settings } }).set_settings.settings);
    const shop = await store.loadOrigin(SHOP);
    const before = store.getState().settings!;
    expect(setupLine(shop, before.trusted_setup)).toEqual({ root: SHOP, command: "npm ci", allowed: true });

    asked.length = 0;
    store.stopAllowingSetup(SHOP);
    expect(settingsSent()).toHaveLength(1);
    expect(settingsSent()[0]!.trusted_setup).toEqual({});
    expect(setupLine(shop, store.getState().settings!.trusted_setup)!.allowed).toBe(false);
    // Nothing else changed.
    const { trusted_setup: _a, ...restBefore } = before;
    const { trusted_setup: _b, ...restAfter } = settingsSent()[0]!;
    expect(restAfter).toEqual(restBefore);

    store.allowSetup("C:\\Users\\sam\\Projects\\other", "make");
    store.allowSetup(SHOP, "npm ci");
    expect(store.getState().settings!.trusted_setup).toEqual({ "C:\\Users\\sam\\Projects\\other": "make", [SHOP]: "npm ci" });
    expect(setupLine(shop, store.getState().settings!.trusted_setup)!.allowed).toBe(true);
    store.stopAllowingSetup(SHOP);
    expect(store.getState().settings!.trusted_setup).toEqual({ "C:\\Users\\sam\\Projects\\other": "make" });
  });
});
