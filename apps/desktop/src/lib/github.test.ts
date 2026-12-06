// GitHub accounts and a project's repository, without the screens: an
// account's row, the Repository line each way, what the forms send, the
// questions, Pull's sentence and Push's title, and "From GitHub…"'s rows.

import { describe, expect, it } from "vitest";

import {
  accountChoices,
  accountRow,
  cloneRequest,
  COMPUTERS_OWN,
  createQuestion,
  createRequest,
  defaultRepositoryName,
  ghLoginRequest,
  HOW_GH,
  HOW_TOKEN,
  loginAdded,
  projectOfRepository,
  pullOf,
  pushedWords,
  pushTitle,
  removeGithubQuestion,
  repositoryLine,
  repositorySetRequest,
  repositoryUrl,
  tokenElsewhere,
  tokenFormProblem,
  tokenFormValues,
  typedRepository,
  usableAccounts,
  whoOf,
} from "./github";
import type { GithubAccount } from "./types";

const WORK: GithubAccount = { id: "gh-work", label: "Work", host: "github.com", login: "sam-at-acme", kind: "token", usable: true };
const OLD: GithubAccount = { id: "gh-old", label: "Personal", host: "github.com", login: "sam-old", kind: "gh", usable: false };
const ENTERPRISE: GithubAccount = { id: "gh-ent", label: "Acme", host: "github.acme.dev", login: "sam", kind: "gh", usable: true };
const REPO = { host: "github.com", owner: "acme", name: "billing-api" };

describe("an account's row", () => {
  it("has its name, its login and how it is kept", () => {
    expect(accountRow(WORK)).toEqual({ label: "Work", who: "sam-at-acme", how: HOW_TOKEN, usable: true });
    expect(accountRow(OLD)).toEqual({ label: "Personal", who: "sam-old", how: HOW_GH, usable: false });
    expect(HOW_GH).toBe("from the GitHub program on this computer");
    expect(HOW_TOKEN).toBe("a token kept by Octet");
  });

  it("names the host only when it is not github.com", () => {
    expect(accountRow(ENTERPRISE).who).toBe("sam on github.acme.dev");
    expect(whoOf("octocat", "GitHub.com")).toBe("octocat");
    // GitHub has not said yet.
    expect(whoOf("", "github.com")).toBe("");
  });

  it("is usable unless the engine says it is not", () => {
    const { usable: _usable, ...unsaid } = WORK;
    expect(accountRow(unsaid as GithubAccount).usable).toBe(true);
    expect(usableAccounts([WORK, OLD, ENTERPRISE]).map((account) => account.id)).toEqual(["gh-work", "gh-ent"]);
    expect(usableAccounts(undefined)).toEqual([]);
  });

  it("is removed after Octet's own question", () => {
    expect(removeGithubQuestion("Work")).toEqual({
      title: "Remove Work?",
      body: "Projects that use it will push as before, without an account.",
      yes: "Remove",
      destroys: true,
    });
  });
});

describe("what the Add forms send", () => {
  it("a login of the GitHub program: its login is its name", () => {
    expect(ghLoginRequest({ host: "github.com", login: "sam-builds", active: true }, "id-1")).toEqual({
      id: "id-1",
      label: "sam-builds",
      host: "github.com",
      login: "sam-builds",
      kind: "gh",
    });
    // A fresh id each time.
    const one = ghLoginRequest({ host: "github.com", login: "a", active: false });
    const two = ghLoginRequest({ host: "github.com", login: "a", active: false });
    expect(one.id).not.toBe(two.id);
  });

  it("knows a login that is an account already", () => {
    const accounts = [OLD, WORK];
    expect(loginAdded(accounts, { host: "github.com", login: "SAM-OLD", active: false })).toBe(true);
    // The same login kept as a token is another account.
    expect(loginAdded(accounts, { host: "github.com", login: "sam-at-acme", active: false })).toBe(false);
    expect(loginAdded(accounts, { host: "github.acme.dev", login: "sam-old", active: false })).toBe(false);
  });

  it("a token: a name and the token, tidied; what is missing said first", () => {
    expect(tokenFormProblem({ label: " ", token: "ghp_x" })).toBe("A GitHub account needs a name.");
    expect(tokenFormProblem({ label: "Work", token: "  " })).toBe("Paste the token first.");
    expect(tokenFormProblem({ label: "Work", token: "ghp_x" })).toBeNull();
    expect(tokenFormValues({ label: " Work ", token: " ghp_x\n" })).toEqual({ label: "Work", token: "ghp_x" });
  });

  it("on another computer the token is added on a computer", () => {
    expect(tokenElsewhere("Office PC")).toBe("Add it on Office PC, or on another of your computers: it is then shared with your other computers.");
  });
});

describe("the Repository row", () => {
  it("from a remote: its name, its page, the remote", () => {
    expect(repositoryLine({ repository: REPO, remote: "origin", over_ssh: false })).toEqual({
      name: "acme/billing-api",
      url: "https://github.com/acme/billing-api",
      how: "from the remote origin",
      overSsh: false,
      setHere: false,
    });
  });

  it("set here, over SSH", () => {
    expect(repositoryLine({ repository: REPO, over_ssh: true })).toMatchObject({ how: "set here", overSsh: true, setHere: true });
    expect(repositoryLine({ repository: REPO, remote: " ", over_ssh: undefined })).toMatchObject({ how: "set here", overSsh: false });
  });

  it("none", () => {
    expect(repositoryLine({})).toBeNull();
    expect(repositoryLine({ repository: null, remote: "origin" })).toBeNull();
  });

  it("an enterprise host's page", () => {
    expect(repositoryUrl({ host: "github.acme.dev", owner: "a", name: "b" })).toBe("https://github.acme.dev/a/b");
    expect(repositoryUrl({ host: "", owner: "a", name: "b" })).toBe("https://github.com/a/b");
  });
});

describe("the GitHub account select", () => {
  it("has the computer's own first, then each account; one no longer usable marked", () => {
    expect(accountChoices([WORK, OLD])).toEqual([
      { value: "", label: COMPUTERS_OWN, usable: true },
      { value: "gh-work", label: "Work (sam-at-acme)", usable: true },
      { value: "gh-old", label: "⚠ Personal (sam-old)", usable: false },
    ]);
    expect(COMPUTERS_OWN).toBe("The computer's own");
  });
});

describe("what Connect, the account and Create send", () => {
  it("Connect takes owner/name, or the repository's address pasted whole", () => {
    expect(typedRepository(" acme/shop-site ")).toBe("acme/shop-site");
    expect(typedRepository("https://github.com/acme/shop-site.git")).toBe("acme/shop-site");
    expect(typedRepository("https://github.com/acme/shop-site/")).toBe("acme/shop-site");
    expect(typedRepository("git@github.com:acme/shop-site.git")).toBe("acme/shop-site");
    // Anything else as typed: the engine says what is wrong with it.
    expect(typedRepository("shop-site")).toBe("shop-site");
  });

  it("Connect keeps the account the project has", () => {
    expect(repositorySetRequest("C:\\p", { github_account: "gh-work" }, { repository: "https://github.com/acme/p" })).toEqual({
      dir: "C:\\p",
      repository: "acme/p",
      account: "gh-work",
    });
    expect(repositorySetRequest("C:\\p", undefined, { repository: "acme/p" })).toEqual({ dir: "C:\\p", repository: "acme/p", account: null });
  });

  it("the account sends the repository the project has with it", () => {
    expect(repositorySetRequest("C:\\p", { repository: REPO, github_account: null }, { account: "gh-work" })).toEqual({
      dir: "C:\\p",
      repository: "acme/billing-api",
      host: "github.com",
      account: "gh-work",
    });
    // The computer's own; no repository known.
    expect(repositorySetRequest("C:\\p", {}, { account: null })).toEqual({ dir: "C:\\p", repository: null, account: null });
  });

  it("Create asks first, private by its own words, public by others", () => {
    expect(createQuestion("sam-at-acme", " notes ", true)).toEqual({ title: "Create sam-at-acme/notes on GitHub?", body: "It will be private.", yes: "Create" });
    expect(createQuestion("sam-at-acme", "notes", false).body).toBe("It will be public: anyone can see it.");
    expect(createRequest("C:\\p", " notes ", true, "gh-work")).toEqual({ dir: "C:\\p", name: "notes", private: true, account: "gh-work" });
  });

  it("a new repository is named after its folder", () => {
    expect(defaultRepositoryName("shop-site")).toBe("shop-site");
    expect(defaultRepositoryName("Spring sale (2026)")).toBe("Spring-sale-2026");
  });
});

describe("Work to merge", () => {
  it("says what GitHub has that the branch has not", () => {
    expect(pullOf({ to_pull: 3, remote: "origin" }, { repository: REPO })).toEqual({ count: 3, sentence: "GitHub has 3 newer commits." });
    expect(pullOf({ to_pull: 1, remote: "origin" }, { repository: REPO })?.sentence).toBe("GitHub has 1 newer commit.");
    // A remote that is not GitHub is named.
    expect(pullOf({ to_pull: 2, remote: "gitlab" }, {})?.sentence).toBe("gitlab has 2 newer commits.");
    expect(pullOf({ to_pull: 0, remote: "origin" }, { repository: REPO })).toBeNull();
    expect(pullOf({ to_pull: null, remote: "origin" }, undefined)).toBeNull();
    expect(pullOf({ remote: "origin" }, undefined)).toBeNull();
  });

  it("Push says who pushes, unless the person's own SSH key does", () => {
    expect(pushTitle("Work", false)).toBe("Pushes as Work");
    expect(pushTitle("Work", true)).toBeUndefined();
    expect(pushTitle(null, false)).toBeUndefined();
  });
});

describe("From GitHub…", () => {
  const projects = [
    { dir: "C:\\Users\\sam\\Projects\\billing-api", repository: REPO },
    { dir: "C:\\Users\\sam\\Projects\\shop-site", repository: null },
    { dir: "C:\\Users\\sam\\Projects\\notes" },
  ];

  it("knows a repository that is a project there already", () => {
    expect(projectOfRepository(projects, { owner: "ACME", name: "Billing-API" }, "github.com")?.dir).toBe("C:\\Users\\sam\\Projects\\billing-api");
    expect(projectOfRepository(projects, { owner: "acme", name: "shop-site" }, "github.com")).toBeUndefined();
    // The same name on another host is another repository.
    expect(projectOfRepository(projects, { owner: "acme", name: "billing-api" }, "github.acme.dev")).toBeUndefined();
    expect(projectOfRepository(null, { owner: "acme", name: "billing-api" }, "github.com")).toBeUndefined();
  });

  it("says when it was last pushed", () => {
    const now = Date.parse("2026-12-03T12:00:00Z");
    expect(pushedWords({ pushed_at: "2026-12-01T12:00:00Z" }, now)).toBe("pushed 2d ago");
    expect(pushedWords({ pushed_at: null }, now)).toBeNull();
    expect(pushedWords({ pushed_at: "soon" }, now)).toBeNull();
  });

  it("fetches as the account chosen", () => {
    expect(cloneRequest({ owner: "acme", name: "shop-site" }, "gh-work")).toEqual({ address: "acme/shop-site", account: "gh-work" });
  });
});
