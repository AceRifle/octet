// A project's threads merged together, as the page does it against the
// stand-in engine (capability `project_merge`): the section fills in and
// follows the engine's notice; Merge, Commit and merge, Update, Undo, Push;
// Merge all after Octet's question, with a clash in the middle and with a
// check that fails; "Let the AI sort it out" puts the text into the thread's
// box and sends nothing; the check command set and cleared; an engine
// without the capability; a device that may only look.

import { beforeEach, describe, expect, it, vi } from "vitest";

import type { Asked } from "./confirm";
import { rowActions, rowsOf, sortOutText } from "./projectwork";
import type { Request } from "./types";

type Store = typeof import("./store");
type Switches = { without: (name: string | null) => void; checkFails: (on: boolean) => void; clashLater: (id: string) => void };
type Backend = Awaited<ReturnType<typeof import("./bridge")["backend"]>>;

const API = "C:\\Users\\sam\\Projects\\billing-api";
const SHOP = "C:\\Users\\sam\\Projects\\shop-site";
const CLASH_FILES = ["src/customers/model.ts", "src/invoices/render.ts"];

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
let held: Map<string, Promise<void>>;
let api: Backend;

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
  api = await bridge.backend();
  if (without !== null) pretend().without(without);
  const request = api.request.bind(api);
  api.request = async (req, machine) => {
    asked.push(req);
    const key = typeof req === "object" ? Object.keys(req)[0] : req;
    const wait = key === undefined ? undefined : held.get(key);
    if (wait !== undefined) await wait;
    return request(req, machine);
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
  await until(() => store.getState().phase === "ready" && "t1" in store.getState().threads, "the page never was ready");
  await until(() => store.getState().capabilities !== null, "the engine never said what it can do");
  return store;
}

const kinds = (key: string) => asked.filter((req) => typeof req === "object" && key in req);
const workOf = (store: Store) => store.projectWorkOf(store.getState(), API, null);
const entry = (store: Store, id: string) => workOf(store)?.threads.find((thread) => thread.thread === id);
const saidOf = (store: Store) => store.projectSaidOf(store.getState(), API, null);

/** The billing API's page is open: its work asked for and known. */
async function withWork(without: string | null = null): Promise<Store> {
  const store = await open(without);
  await until(() => store.getState().projectLists[""] !== undefined, "no projects");
  await store.loadProjectWork(API, null);
  return store;
}

beforeEach(() => {
  asked = [];
  questions = [];
  answers = [];
  held = new Map();
  vi.stubGlobal("location", { search: "" });
  vi.stubGlobal("window", {});
  vi.stubGlobal("document", { hidden: true });
  vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => undefined, removeItem: () => undefined });
});

describe("the Work to merge section", () => {
  it("fills in from the engine, in each thread's state, and follows the engine's notice", async () => {
    const store = await withWork();
    expect(kinds("project_work")).toEqual([{ project_work: { dir: API } }]);
    const work = workOf(store)!;
    expect([work.branch, work.to_push]).toEqual(["main", 2]);
    const busy = (id: string) => store.threadBusy(store.getState(), id);
    const { rows, merged } = rowsOf(work, busy);
    expect(rows.map((row) => [row.work.thread, row.state.kind])).toEqual([
      ["t12", "ready"],
      ["t4", "ready"],
      ["t11", "uncommitted"],
      ["t13", "clash"],
      ["t14", "combining"],
      ["t15", "working"],
    ]);
    expect(merged).toEqual([]);
    expect(store.threadTitleOf(store.getState(), "t13", null)).toBe("Rename the customer fields");
    // Update brings main in; the engine then tells the window, which asks nothing again.
    expect(await store.updateInSection(API, null, "t12")).toBe(true);
    expect(saidOf(store)).toEqual({ lines: [{ text: "Brought in 4 commits from main." }], check: null });
    await until(() => entry(store, "t12")?.behind === 0, "the notice never came");
    expect(kinds("project_work")).toHaveLength(1);
  });

  it("merges one thread, and says so in the section", async () => {
    const store = await withWork();
    expect(await store.mergeInSection(API, null, "t4")).toBe(true);
    expect(kinds("merge").at(-1)).toEqual({ merge: { thread: "t4" } });
    expect(saidOf(store)?.lines).toEqual([{ text: "Merged octet/why-are-invoices-sent-twice-7be21f04 into main." }]);
    await until(() => entry(store, "t4")?.ahead === 0, "the notice never came");
    expect(workOf(store)?.to_push).toBe(6);
    // Nothing in a notice.
    expect(store.getState().toasts.filter((toast) => toast.text.includes("Merged"))).toEqual([]);
  });

  it("commits with the person's message, then merges", async () => {
    const store = await withWork();
    expect(await store.commitAndMerge(API, null, "t11", "  Retry webhooks  ")).toBe(true);
    const order = asked.filter((req) => typeof req === "object" && ("commit" in req || "merge" in req));
    expect(order).toEqual([{ commit: { thread: "t11", message: "Retry webhooks" } }, { merge: { thread: "t11" } }]);
    expect(saidOf(store)?.lines[0]?.text).toBe("Committed as 3f9c2ab. Merged octet/retry-failed-webhooks-1c0a7e52 into main.");
    // A commit refused keeps the message's form open, and says why.
    expect(await store.commitAndMerge(API, null, "t14", "Too soon")).toBe(false);
    expect(saidOf(store)?.lines[0]).toMatchObject({ warn: true, text: expect.stringContaining("still have both versions") });
  });

  it("says the engine's refusal of an Update that would clash", async () => {
    const store = await withWork();
    await store.updateInSection(API, null, "t13");
    expect(saidOf(store)?.lines).toEqual([
      { text: `These files were changed both here and in main: ${CLASH_FILES.join(", ")}. Nothing was changed.`, warn: true },
    ]);
  });

  it("merges all after Octet's question; a clash in the middle stops it, with the AI offered to sort it out", async () => {
    const store = await withWork();
    pretend().clashLater("t12");
    answers = [true];
    const go = hold("project_merge_all");
    const merging = store.mergeAll(API, null);
    await until(() => kinds("project_merge_all").length > 0, "the engine was never asked");
    expect(questions[0]).toMatchObject({
      title: "Merge 3 threads into main?",
      body: "Why are invoices sent twice?\nAdd a PDF of each invoice\nRetry failed webhooks (its changes are committed first)\nThen `npm test` is run.",
      yes: "Merge all",
    });
    expect(questions[0]?.destroys).toBeUndefined();
    // Oldest activity first, the ones that clash, combine or work left out.
    expect(kinds("project_merge_all")[0]).toEqual({ project_merge_all: { dir: API, threads: ["t4", "t12", "t11"] } });
    // The section says it is merging, and its buttons wait.
    expect(store.projectRunOf(store.getState(), API, null)).toEqual({ what: "merge-all", thread: null });
    expect(await store.mergeInSection(API, null, "t4")).toBe(false);
    go();
    // While it runs, the engine takes no message for the project's threads.
    await tick(50);
    await expect(api.request({ send: { thread: "t4", text: "One more thing" } })).rejects.toThrow(
      "This project is being merged. Send it again in a moment.",
    );
    expect(await merging).toBe(true);
    expect(store.projectRunOf(store.getState(), API, null)).toBeUndefined();
    expect(saidOf(store)).toEqual({
      lines: [
        {
          text: 'Merged 1 thread. "Add a PDF of each invoice" clashes with main in src/invoices/send.ts, src/invoices/pdf.ts: the rest was left.',
          warn: true,
          sortOut: "t12",
        },
      ],
      check: null,
    });
  }, 15_000);

  it("merges all and says the check failed, with what it printed", async () => {
    const store = await withWork();
    pretend().checkFails(true);
    answers = [true];
    expect(await store.mergeAll(API, null)).toBe(true);
    const said = saidOf(store)!;
    expect(said.lines).toEqual([{ text: "Merged 3 threads." }]);
    expect(said.check?.ok).toBe(false);
    expect(said.check?.said).toContain("1 failed");
  }, 15_000);

  it("asks nothing of the engine when the question is answered no", async () => {
    const store = await withWork();
    answers = [false];
    expect(await store.mergeAll(API, null)).toBe(false);
    expect(kinds("project_merge_all")).toEqual([]);
  });

  it("lets the AI sort out a clash: the thread opens with the text in its box, and nothing is sent", async () => {
    const store = await withWork();
    const { unsent } = await import("./unsent");
    expect(await store.sortOutInSection(API, null, "t13")).toBe(true);
    expect(kinds("thread_update").at(-1)).toEqual({ thread_update: { thread: "t13", leave_open: true } });
    expect(store.getState().selected).toBe("t13");
    expect(store.getState().view).toBe("chat");
    expect(unsent.get("t13")).toBe(sortOutText("main", CLASH_FILES));
    expect(kinds("send")).toEqual([]);
    expect(saidOf(store)).toBeUndefined();
    // The combining is left open: the row says so after the engine's notice.
    await until(() => entry(store, "t13")?.combining !== null, "the notice never came");
  });

  it("says the latest was brought in, and offers Merge, when there was no clash after all", async () => {
    const store = await withWork();
    await store.sortOutInSection(API, null, "t12");
    expect(saidOf(store)?.lines).toEqual([{ text: "Brought in the latest from main.", merge: "t12" }]);
    expect(store.getState().selected).not.toBe("t12");
  });

  it("undoes a combining after asking", async () => {
    const store = await withWork();
    answers = [false];
    expect(await store.undoInSection(API, null, "t14")).toBe(false);
    expect(kinds("thread_update_undo")).toEqual([]);
    answers = [true];
    expect(await store.undoInSection(API, null, "t14")).toBe(true);
    expect(questions.at(-1)).toMatchObject({ title: "Undo the combining?", body: "The copy goes back to how it was before.", yes: "Undo" });
    expect(saidOf(store)?.lines).toEqual([{ text: "Undone: the copy is as it was before." }]);
    await until(() => entry(store, "t14")?.combining === null, "the notice never came");
  });

  it("pushes the project's branch", async () => {
    const store = await withWork();
    expect(await store.pushProject(API, null)).toBe(true);
    expect(saidOf(store)?.lines).toEqual([{ text: "Pushed main: 2 commits." }]);
    await until(() => workOf(store)?.to_push === 0, "the notice never came");
  });

  it("keeps the command run after merging, and takes it away again", async () => {
    const store = await withWork();
    expect(store.projectCheckOf(store.getState(), API, null)).toBe("npm test");
    expect(await store.setProjectCheck(API, null, "  cargo test  ")).toBe(true);
    expect(kinds("project_set").at(-1)).toEqual({ project_set: { dir: API, check: "cargo test" } });
    expect(store.projectCheckOf(store.getState(), API, null)).toBe("cargo test");
    expect(await store.setProjectCheck(API, null, "")).toBe(true);
    expect(store.projectCheckOf(store.getState(), API, null)).toBeNull();
    // The name and the pin keep it.
    await store.setProjectCheck(API, null, "npm test");
    await store.pinProject(API, null, true);
    expect(store.projectCheckOf(store.getState(), API, null)).toBe("npm test");
  });

  it("has nothing to merge in a project without copies, and is not there outside git", async () => {
    const store = await withWork();
    await store.loadProjectWork(SHOP, null);
    expect(store.projectWorkOf(store.getState(), SHOP, null)?.threads).toEqual([]);
    await store.loadProjectWork("C:\\Users\\sam\\Documents\\meeting-notes", null);
    expect(store.projectWorkOf(store.getState(), "C:\\Users\\sam\\Documents\\meeting-notes", null)?.branch).toBeNull();
  });
});

describe("a thread's Changes pane", () => {
  it("says a merge refused for a clash with the AI offered beside it", async () => {
    const store = await withWork();
    expect(await store.mergeThreadNow("t13", null)).toEqual({
      text: `This thread and main changed the same files: ${CLASH_FILES.join(", ")}. Bring the project's work into the thread first (Update), then merge.`,
      warn: true,
      sortOut: "t13",
    });
    // Another refusal has no AI beside it.
    expect(await store.mergeThreadNow("t11", null)).toEqual({
      text: "This thread's copy has changes that are not committed. Commit them first, then merge.",
      warn: true,
    });
  });

  it("updates and undoes, asking before the undo", async () => {
    const store = await withWork();
    expect(await store.updateThread("t12", null)).toEqual({ text: "Brought in 4 commits from main." });
    answers = [true];
    expect(await store.askUndoCombining("t14", null)).toEqual({ text: "Undone: the copy is as it was before." });
    answers = [false];
    expect(await store.askUndoCombining("t14", null)).toBeNull();
  });
});

describe("an engine without project_merge", () => {
  it("shows none of it: nothing asked", async () => {
    const store = await open("project_merge");
    await tick(100);
    expect(store.mergesProjects(store.getState(), null)).toBe(false);
    await store.loadProjectWork(API, null);
    expect(kinds("project_work")).toEqual([]);
    expect(store.getState().projectWork).toEqual({});
    expect(store.projectCheckOf(store.getState(), API, null)).toBeNull();
  });
});

describe("a device that may only look", () => {
  it("sees the states and no actions", async () => {
    const store = await withWork();
    const look = { ...store.getState(), connect: { ...(store.getState().connect ?? {}), rights: "look" } } as ReturnType<Store["getState"]>;
    const change = store.changesProjects(look, null);
    expect(change).toBe(false);
    const { rows } = rowsOf(workOf(store)!);
    expect(rows.length).toBeGreaterThan(0);
    for (const row of rows) expect(rowActions(row.state, change)).toEqual([]);
  });
});
