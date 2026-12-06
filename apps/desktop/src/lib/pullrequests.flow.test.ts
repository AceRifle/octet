// A thread's branch and pull request, as the page asks the stand-in engine
// for them: every listed thread once the list is there, the opened thread
// afresh, again after a push or a new pull request, and what the engine tells
// later is taken in. An engine that cannot tell is not asked.

import { beforeEach, describe, expect, it, vi } from "vitest";

import type { Request } from "./types";

type Store = typeof import("./store");
type Switches = { without: (name: string | null) => void };

const tick = (ms = 0) => new Promise<void>((resolve) => setTimeout(resolve, ms));

async function until(what: () => boolean, why: string): Promise<void> {
  for (let waited = 0; waited < 5000; waited += 20) {
    if (what()) return;
    await tick(20);
  }
  throw new Error(`Waited in vain: ${why}`);
}

/** Every request the page made, with the computer it went to. */
let asked: { req: Request; machine: string | null | undefined }[];

type PullRequestsAsk = Extract<Request, { pull_requests: unknown }>["pull_requests"];
/** The page's questions about branches and pull requests to this computer's engine, in order. */
const questions = (): PullRequestsAsk[] =>
  asked.flatMap(({ req, machine }) =>
    typeof req === "object" && "pull_requests" in req && (machine ?? null) === null ? [req.pull_requests] : [],
  );

/**
 * The questions asked afresh since the first `before` ones. (Every listed
 * thread may be asked about meanwhile too, not afresh, as the page reads
 * the engine again when Connect is read.)
 */
const freshSince = (before: number): PullRequestsAsk[] => questions().slice(before).filter((question) => question.fresh === true);

async function open(without: string | null = null): Promise<Store> {
  vi.resetModules();
  await import("./mock");
  const bridge = await import("./bridge");
  const api = await bridge.backend();
  // (The switches are those of the pretend engine just made.)
  if (without !== null) (globalThis as unknown as { octetMock: Switches }).octetMock.without(without);
  const request = api.request.bind(api);
  api.request = (req, machine) => {
    asked.push({ req, machine });
    return request(req, machine);
  };
  const store = await import("./store");
  await store.start();
  await until(() => store.getState().phase === "ready" && "t1" in store.getState().threads, "the page never was ready");
  return store;
}

beforeEach(() => {
  asked = [];
  vi.stubGlobal("location", { search: "" });
  vi.stubGlobal("window", {});
  vi.stubGlobal("document", { hidden: true });
  vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => undefined, removeItem: () => undefined });
});

describe("a thread's pull request", () => {
  it("is asked for every listed thread once the list is there, and kept", async () => {
    const store = await open();
    await until(() => "t1" in store.getState().threadGit, "nothing was asked");
    const [first] = questions();
    const listed = Object.values(store.getState().threads)
      .filter((thread) => !(thread.meta.id in store.getState().home))
      .map((thread) => thread.meta.id);
    expect(first?.fresh).toBeUndefined();
    expect([...(first?.threads ?? [])].sort()).toEqual([...listed].sort());

    const known = store.getState().threadGit;
    expect(known.t1).toMatchObject({ branch: "fix/checkout-rounding", pull_request: { number: 142, state: "open" } });
    expect(known.t3?.pull_request?.state).toBe("draft");
    expect(known.t4?.pull_request?.state).toBe("merged");
    expect(known.t5?.pull_request?.state).toBe("closed");
    expect(known.t9).toEqual({ thread: "t9", branch: "main", pull_request: null });
    // Not in git, and just a conversation: no branch.
    expect(known.t6).toEqual({ thread: "t6", branch: null, pull_request: null });
    expect(known.t10?.branch).toBeNull();
  });

  it("is looked for afresh for the thread that is opened, and that one only", async () => {
    const store = await open();
    await until(() => questions().length > 0, "nothing was asked");
    const before = questions().length;
    store.selectThread("t4");
    await until(() => freshSince(before).length > 0, "the opened thread was not asked about");
    expect(freshSince(before)).toEqual([{ threads: ["t4"], fresh: true }]);
  });

  it("is looked for again after a push, and a new one is told by the engine", async () => {
    const store = await open();
    await until(() => "t4" in store.getState().threadGit, "nothing was asked");
    let before = questions().length;
    expect(await store.review({ push: { thread: "t4" } })).toBe(true);
    await until(() => freshSince(before).length > 0, "nothing was asked after the push");
    expect(freshSince(before)).toEqual([{ threads: ["t4"], fresh: true }]);

    before = questions().length;
    expect(await store.review({ pull_request: { thread: "t4", title: "Send each invoice once" } })).toBe(true);
    // (The engine tells what it found by itself, and the page asks too.)
    await until(() => store.getState().threadGit.t4?.pull_request?.number === 128, "the new pull request was not taken in");
    expect(store.getState().threadGit.t4?.pull_request).toMatchObject({ state: "open", title: "Send each invoice once" });
    await until(() => freshSince(before).length > 0, "nothing was asked after the pull request");
    // A merge into the project folder is not a reason to ask.
    before = questions().length;
    await store.review({ merge: { thread: "t4" } });
    await tick(50);
    expect(freshSince(before)).toEqual([]);
  });

  it("is not asked of an engine that cannot tell", async () => {
    const store = await open("pull_requests");
    await until(() => store.getState().capabilities !== null && !store.getState().capabilities!.includes("pull_requests"), "the engine still says it can");
    store.selectThread("t1");
    await tick(100);
    expect(questions()).toEqual([]);
    // (Server's engine can, and is asked about its own threads.)
    expect(Object.keys(store.getState().threadGit).filter((thread) => thread.startsWith("t"))).toEqual([]);
  });
});
