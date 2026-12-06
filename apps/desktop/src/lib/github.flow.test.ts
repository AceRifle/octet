// GitHub accounts and a project's repository (capability `github_accounts`),
// as the page does it against the stand-in engine: Settings → Accounts' rows,
// a login of the GitHub program added, a token pasted (accepted and refused:
// the token goes to the window's own program and is in no request), an
// account removed after Octet's question; a project's account set, its
// repository connected and made on GitHub (private unless switched, asked
// first, a refusal said); Pull and Push in "Work to merge"; "From GitHub…";
// an engine without the capability; a device that may only look.

import { beforeEach, describe, expect, it, vi } from "vitest";

import type { Asked } from "./confirm";
import { pullOf, repositoryLine } from "./github";
import type { Request } from "./types";

type Store = typeof import("./store");
type Switches = { without: (name: string | null) => void; rights: (to: "everything" | "look") => void; shopNoRemote: (on?: boolean) => void };
type Backend = Awaited<ReturnType<typeof import("./bridge")["backend"]>>;

const API = "C:\\Users\\sam\\Projects\\billing-api";
const SHOP = "C:\\Users\\sam\\Projects\\shop-site";
const TOKEN = "ghp_pretendTokenForTheTest42";

const tick = (ms = 0) => new Promise<void>((resolve) => setTimeout(resolve, ms));

async function until(what: () => boolean, why: string): Promise<void> {
  for (let waited = 0; waited < 8000; waited += 10) {
    if (what()) return;
    await tick(10);
  }
  throw new Error(`Waited in vain: ${why}`);
}

const pretend = () => (globalThis as unknown as { octetMock: Switches }).octetMock;

let asked: Request[];
let questions: Asked[];
let answers: boolean[];
/** What the window's own program was handed to add a token. */
let handed: [string, string | null, string][];
let api: Backend;

async function open(without: string | null = null): Promise<Store> {
  vi.resetModules();
  await import("./mock");
  const bridge = await import("./bridge");
  api = await bridge.backend();
  if (without !== null) pretend().without(without);
  const request = api.request.bind(api);
  api.request = async (req, machine) => {
    asked.push(req);
    return request(req, machine);
  };
  const addToken = api.addGithubTokenAccount.bind(api);
  api.addGithubTokenAccount = (label, host, token) => {
    handed.push([label, host, token]);
    return addToken(label, host, token);
  };
  const store = await import("./store");
  const seen = new Set<number>();
  store.subscribeStore(() => {
    const shown = store.getState().asking;
    if (shown === null || seen.has(shown.id) || answers.length === 0) return;
    seen.add(shown.id);
    const yes = answers.shift()!;
    questions.push(shown);
    queueMicrotask(() => store.answerQuestion(shown.id, { yes, checked: false }));
  });
  await store.start();
  await until(() => store.getState().phase === "ready", "the page never was ready");
  await until(() => store.getState().capabilities !== null, "the engine never said what it can do");
  await until(() => store.getState().projectLists[""] !== undefined, "no projects");
  return store;
}

/** The page with its GitHub accounts asked for, as Settings and a project's page do. */
async function withAccounts(without: string | null = null): Promise<Store> {
  const store = await open(without);
  await store.loadGithubAccounts(null);
  return store;
}

const kinds = (key: string) => asked.filter((req) => typeof req === "object" && key in req);
const accounts = (store: Store) => store.githubAccountsOf(store.getState(), null) ?? [];
const project = (store: Store, dir: string) => store.projectsOn(store.getState(), null)?.find((entry) => entry.dir === dir);

/** A screen drawn as text, as a person reads it (first paint only). */
async function drawn(element: () => Promise<unknown>): Promise<string> {
  vi.stubGlobal("self", globalThis);
  const { renderToString } = await import("react-dom/server");
  const html = renderToString((await element()) as Parameters<typeof renderToString>[0]);
  return html.replace(/&#x27;/g, "'").replace(/&quot;/g, '"').replace(/&amp;/g, "&");
}
const text = (html: string) => html.replace(/<!-- -->/g, "").replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim();

async function githubGroup(): Promise<string> {
  return drawn(async () => {
    const React = await import("react");
    return React.createElement((await import("../components/GithubAccounts")).GithubAccounts);
  });
}

async function repositoryRows(store: Store, dir: string): Promise<string> {
  const shown = project(store, dir);
  expect(shown, dir).toBeDefined();
  const change = store.changesProjects(store.getState(), null);
  return drawn(async () => {
    const React = await import("react");
    const { RepositoryRows } = await import("../components/ProjectGithub");
    return React.createElement(RepositoryRows, { project: shown!, machine: null, change });
  });
}

beforeEach(() => {
  asked = [];
  questions = [];
  answers = [];
  handed = [];
  vi.stubGlobal("location", { search: "" });
  vi.stubGlobal("window", {});
  vi.stubGlobal("document", { hidden: true, getElementById: () => null });
  vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => undefined, removeItem: () => undefined });
});

describe("Settings → Accounts, the GitHub group", () => {
  it("lists each account with its login and how it is kept; one no longer usable is marked", async () => {
    const store = await withAccounts();
    expect(kinds("github_accounts")).toEqual([{ github_accounts: {} }]);
    expect(accounts(store).map((account) => [account.label, account.usable])).toEqual([
      ["Work", true],
      ["Personal", false],
    ]);
    const page = text(await githubGroup());
    expect(page).toContain("GitHub");
    expect(page).toContain("Work sam-at-acme · a token kept by Octet");
    expect(page).toContain("Personal No longer usable sam-old · from the GitHub program on this computer");
    expect(page).toContain("Add another");
    expect(await githubGroup()).toContain('aria-label="Remove"');
    // No sign-in button of its own.
    expect(page).not.toMatch(/Sign in/);
  });

  it("adds a login of the GitHub program, named as the login", async () => {
    const store = await withAccounts();
    const logins = await store.loadGithubLogins(null);
    expect(logins).toEqual([{ host: "github.com", login: "sam-builds", active: true }]);
    expect(await store.addGithubLogin(logins[0]!, null)).toBeNull();
    expect(kinds("github_account_add")).toEqual([
      { github_account_add: { id: expect.any(String), label: "sam-builds", host: "github.com", login: "sam-builds", kind: "gh" } },
    ]);
    expect(accounts(store).map((account) => account.label)).toEqual(["Work", "Personal", "sam-builds"]);
    expect(store.getState().toasts.map((toast) => toast.text)).toContain("Added sam-builds.");
    // One gh does not have is refused, in the engine's words.
    expect(await store.addGithubLogin({ host: "github.com", login: "nobody", active: false }, null)).toBe(
      "The gh program on this computer has no login nobody on github.com.",
    );
  });

  it("draws both ways of Add: the logins, and the token's form with a password field", async () => {
    await withAccounts();
    vi.stubGlobal("HTMLElement", class {});
    const dialog = (startWith: "gh" | "token") =>
      drawn(async () => {
        const React = await import("react");
        const { AddGithubDialog } = await import("../components/GithubAccounts");
        return React.createElement(AddGithubDialog, { accounts: [], onClose: () => undefined, startWith });
      });
    const gh = await dialog("gh");
    expect(text(gh)).toContain("Add a GitHub account");
    expect(text(gh)).toContain("Use a login of the GitHub program");
    expect(text(gh)).toContain("Paste a token");
    const token = await dialog("token");
    expect(token).toMatch(/<input[^>]*type="password"/);
    expect(text(token)).toContain("Name for this account");
    expect(text(token)).toContain("The token");
    expect(text(token)).not.toMatch(/Sign in/);
  });

  it("adds a pasted token through the window's own program, never in a request", async () => {
    const store = await withAccounts();
    expect(await store.addGithubToken("Laptop", TOKEN)).toBeNull();
    expect(handed).toEqual([["Laptop", null, TOKEN]]);
    expect(JSON.stringify(asked)).not.toContain(TOKEN);
    expect(JSON.stringify(store.getState())).not.toContain(TOKEN);
    expect(accounts(store).map((account) => [account.label, account.kind])).toContainEqual(["Laptop", "token"]);
    expect(store.getState().toasts.map((toast) => toast.text)).toContain("Added Laptop.");
  });

  it("says GitHub's refusal of a token, and adds nothing", async () => {
    const store = await withAccounts();
    const bad = "bad-token-from-an-old-laptop";
    expect(await store.addGithubToken("Laptop", bad)).toBe("GitHub did not accept this token.");
    expect(handed).toEqual([["Laptop", null, bad]]);
    expect(JSON.stringify(asked)).not.toContain(bad);
    expect(accounts(store).map((account) => account.label)).toEqual(["Work", "Personal"]);
  });

  it("removes an account after Octet's question; no asks nothing", async () => {
    const store = await withAccounts();
    answers = [false];
    expect(await store.askRemoveGithubAccount("gh-work", null)).toBe(false);
    expect(kinds("github_account_remove")).toEqual([]);
    answers = [true];
    expect(await store.askRemoveGithubAccount("gh-work", null)).toBe(true);
    expect(questions.at(-1)).toMatchObject({
      title: "Remove Work?",
      body: "Projects that use it will push as before, without an account.",
      yes: "Remove",
      destroys: true,
    });
    expect(kinds("github_account_remove")).toEqual([{ github_account_remove: { id: "gh-work" } }]);
    expect(accounts(store).map((account) => account.label)).toEqual(["Personal"]);
    // The billing API pushes without an account now.
    await until(() => (project(store, API)?.github_account ?? null) === null, "the project still has the account");
  });
});

describe("a project's Repository and GitHub account", () => {
  it("shows the repository from its remote, and the account it acts as", async () => {
    const store = await withAccounts();
    expect(repositoryLine(project(store, API)!)).toMatchObject({ name: "acme/billing-api", how: "from the remote origin", setHere: false });
    const rows = text(await repositoryRows(store, API));
    expect(rows).toContain("Repository acme/billing-api from the remote origin");
    expect(rows).toContain("GitHub account");
    expect(rows).toContain("The computer's own");
    expect(rows).toContain("Work (sam-at-acme)");
    expect(rows).toContain("⚠ Personal (sam-old)");
    expect(await repositoryRows(store, API)).toMatch(/<option value="gh-personal" disabled="">/);
    expect(await repositoryRows(store, API)).toMatch(/<option[^>]*value="gh-work"[^>]*selected/);
  });

  it("offers Connect… and Create on GitHub… when there is none", async () => {
    const store = await withAccounts();
    await store.loadProjectWork(SHOP, null);
    const rows = text(await repositoryRows(store, SHOP));
    expect(rows).toContain("Repository No repository yet.");
    expect(rows).toContain("Connect…");
    expect(rows).toContain("Create on GitHub…");
  });

  it("is not there outside git", async () => {
    const store = await withAccounts();
    const notes = "C:\\Users\\sam\\Documents\\meeting-notes";
    await store.loadProjectWork(notes, null);
    expect(store.projectWorkOf(store.getState(), notes, null)?.branch).toBeNull();
    expect(await repositoryRows(store, notes)).toBe("");
  });

  it("sets the account, sending the repository it has with it", async () => {
    const store = await withAccounts();
    expect(await store.setProjectGithubAccount(API, null, null)).toBeNull();
    expect(kinds("project_repository_set").at(-1)).toEqual({
      project_repository_set: { dir: API, repository: "acme/billing-api", host: "github.com", account: null },
    });
    expect(project(store, API)?.github_account ?? null).toBeNull();
    expect(await store.setProjectGithubAccount(API, null, "gh-work")).toBeNull();
    expect(project(store, API)?.github_account).toBe("gh-work");
  });

  it("connects a repository, and says the engine's refusal", async () => {
    const store = await withAccounts();
    // The shop site's remote points at no repository on GitHub.
    expect(await store.connectRepository(SHOP, null, "acme/shop-site")).toBe(
      "This folder already has a remote that points at no repository on GitHub. Change the remote yourself first.",
    );
    pretend().shopNoRemote(true);
    expect(await store.connectRepository(SHOP, null, "https://github.com/acme/shop-site.git")).toBeNull();
    expect(kinds("project_repository_set").at(-1)).toEqual({ project_repository_set: { dir: SHOP, repository: "acme/shop-site", account: null } });
    expect(repositoryLine(project(store, SHOP)!)?.name).toBe("acme/shop-site");
  });

  it("makes a repository on GitHub after Octet's question, private unless switched", async () => {
    const store = await withAccounts();
    // The form starts with the folder's name, the first usable account and Private on.
    const form = await drawn(async () => {
      const React = await import("react");
      const { CreateForm } = await import("../components/ProjectGithub");
      return React.createElement(CreateForm, { project: project(store, SHOP)!, machine: null, accounts: accounts(store), onClose: () => undefined });
    });
    expect(form).toMatch(/value="shop-site"/);
    expect(form).toMatch(/role="switch" aria-checked="true" aria-label="Private"/);
    expect(form).toMatch(/<option value="gh-work" selected/);
    expect(form).not.toContain("gh-personal");

    // No: nothing is made.
    answers = [false];
    expect(await store.createRepository(SHOP, null, "shop-site", true, "gh-work")).toEqual({ asked: false, problem: null });
    expect(questions.at(-1)).toMatchObject({ title: "Create sam-at-acme/shop-site on GitHub?", body: "It will be private.", yes: "Create" });
    expect(kinds("project_repository_create")).toEqual([]);

    // Refused: the folder has a remote already.
    answers = [true];
    const refused = await store.createRepository(SHOP, null, "shop-site", true, "gh-work");
    expect(refused).toEqual({ asked: true, problem: "This folder already has a remote, so no new repository was made. Choose the repository it points at instead." });

    // Made, public.
    pretend().shopNoRemote(true);
    answers = [true];
    expect(await store.createRepository(SHOP, null, " shop-site ", false, "gh-work")).toEqual({ asked: true, problem: null });
    expect(questions.at(-1)?.body).toBe("It will be public: anyone can see it.");
    expect(kinds("project_repository_create").at(-1)).toEqual({
      project_repository_create: { dir: SHOP, name: "shop-site", private: false, account: "gh-work" },
    });
    expect(repositoryLine(project(store, SHOP)!)?.name).toBe("sam-at-acme/shop-site");
    expect(project(store, SHOP)?.github_account).toBe("gh-work");
  });
});

describe("Work to merge", () => {
  it("says what GitHub has, with Pull beside Push, and Push says who pushes", async () => {
    const store = await withAccounts();
    await store.loadProjectWork(API, null);
    const work = store.projectWorkOf(store.getState(), API, null)!;
    expect(pullOf(work, project(store, API))?.sentence).toBe("GitHub has 1 newer commit.");
    const section = await drawn(async () => {
      const React = await import("react");
      const { WorkSection } = await import("../components/WorkToMerge");
      return React.createElement(WorkSection, { dir: API, machine: null });
    });
    expect(text(section)).toContain("GitHub has 1 newer commit.");
    // Pull beside Push, before it; Push says who pushes.
    expect(text(section)).toMatch(/Pull Push/);
    expect(section).toMatch(/<button[^>]*title="Pushes as Work"[^>]*>(?:(?!<\/button>).)*Push/);
  });

  it("says a refused Pull in the section, and pulls once the work is pushed", async () => {
    const store = await withAccounts();
    await store.loadProjectWork(API, null);
    await store.pullProject(API, null);
    expect(store.projectSaidOf(store.getState(), API, null)?.lines).toEqual([
      { text: "This folder and GitHub both have new work. Push or merge yours first, or combine them yourself.", warn: true },
    ]);
    expect(await store.pushProject(API, null)).toBe(true);
    expect(await store.pullProject(API, null)).toBe(true);
    expect(kinds("project_pull").at(-1)).toEqual({ project_pull: { dir: API } });
    expect(store.projectSaidOf(store.getState(), API, null)?.lines[0]?.text).toMatch(/^Brought in 1 commit from GitHub\.$/);
    await until(() => (store.projectWorkOf(store.getState(), API, null)?.to_pull ?? 0) === 0, "the notice never came");
  });
});

describe("From GitHub…", () => {
  it("lists an account's repositories, searches them, and fetches one as that account", async () => {
    const store = await withAccounts();
    const repos = await store.loadGithubRepos(null, "gh-work", "");
    expect(repos.map((repo) => `${repo.owner}/${repo.name}`)).toEqual(["acme/billing-api", "sam-at-acme/notes-search", "acme/shop-site"]);
    expect(kinds("github_repositories")).toEqual([{ github_repositories: { account: "gh-work" } }]);
    expect((await store.loadGithubRepos(null, "gh-work", " notes ")).map((repo) => repo.name)).toEqual(["notes-search"]);
    expect(kinds("github_repositories").at(-1)).toEqual({ github_repositories: { account: "gh-work", search: "notes" } });
    // One no longer usable says why.
    await expect(store.loadGithubRepos(null, "gh-personal", "")).rejects.toThrow(/cannot be used now/);

    await store.cloneFromGithub(null, { owner: "sam-at-acme", name: "notes-search" }, "gh-work", true);
    expect(kinds("project_clone").at(-1)).toEqual({ project_clone: { address: "sam-at-acme/notes-search", account: "gh-work" } });
    await until(() => store.getState().clone?.done != null, "the clone never ended");
    const path = store.getState().clone!.done!;
    expect(path).toBe("C:\\Users\\sam\\Projects\\notes-search");
    await until(() => store.getState().draft.project === path, "the fetched project was not chosen");
  });

  it("offers the panel only while an account is usable", async () => {
    const { usableAccounts } = await import("./github");
    const store = await withAccounts();
    expect(usableAccounts(accounts(store)).map((account) => account.id)).toEqual(["gh-work"]);
    answers = [true];
    await store.askRemoveGithubAccount("gh-work", null);
    expect(usableAccounts(accounts(store))).toEqual([]);
  });
});

describe("an engine without github_accounts", () => {
  it("shows none of it: nothing asked", async () => {
    const store = await withAccounts("github_accounts");
    await tick(100);
    expect(store.hasGithub(store.getState(), null)).toBe(false);
    await store.loadGithubAccounts(null);
    expect(kinds("github_accounts")).toEqual([]);
    expect(store.githubAccountsOf(store.getState(), null)).toBeUndefined();
    expect(await githubGroup()).toBe("");
    expect(await repositoryRows(store, API)).toBe("");
  });
});

describe("a device that may only look", () => {
  it("sees the rows, and no controls", async () => {
    const store = await withAccounts();
    pretend().rights("look");
    await until(() => store.getState().connect?.rights === "look", "the rights never came");
    expect(store.changesGithub(store.getState(), null)).toBe(false);
    const group = await githubGroup();
    expect(text(group)).toContain("Work sam-at-acme · a token kept by Octet");
    expect(text(group)).not.toContain("Add another");
    expect(group).not.toContain('aria-label="Remove"');
    const rows = await repositoryRows(store, API);
    expect(text(rows)).toContain("Repository acme/billing-api from the remote origin");
    expect(text(rows)).toContain("GitHub account Work (sam-at-acme)");
    expect(rows).not.toContain("<select");
    expect(rows).not.toContain("Repository actions");
  });
});
