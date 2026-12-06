// Deleting a thread, as the page does it against the stand-in engine (capability
// `thread_delete`): the thread menu offers it, Octet's own dialog asks at once,
// what goes with the thread is filled in when its engine has said (the thread's
// own copy of the project as a box to tick), a yes takes the thread out of the
// list at once, a refusal puts it back; and the thread leaves everything the
// window keeps of it, also when it was deleted from another window or device.

import { beforeEach, describe, expect, it, vi } from "vitest";

import type { Asked } from "./confirm";
import type { Request } from "./types";

type Store = typeof import("./store");
type Actions = typeof import("./threadactions");
type Switches = {
  without: (name: string | null) => void;
  refuseDelete: (on: boolean) => void;
  deletedElsewhere: (id: string) => void;
};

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
/** The questions as they stood when the person answered them, in order. */
let questions: Asked[];
/**
 * What the person answers, in order (none left: they do not answer, the
 * test does). `look`: they wait until the engine's answer is in the dialog.
 */
let answers: { yes: boolean; checked?: boolean; look?: boolean }[];
/** The thread_delete_look request fails (an engine that cannot say). */
let lookFails: boolean;
/** Requests held back until the test lets them go, by their key. */
let held: Map<string, Promise<void>>;

interface Page {
  store: Store;
  actions: Actions;
  dictation: typeof import("./dictation");
}

/** Hold back the requests of a kind until the returned function is called. */
function hold(key: string): () => void {
  let go = () => undefined as void;
  held.set(key, new Promise<void>((resolve) => (go = resolve)));
  return () => {
    held.delete(key);
    go();
  };
}

async function open(without: string | null = null): Promise<Page> {
  vi.resetModules();
  await import("./mock");
  const bridge = await import("./bridge");
  const api = await bridge.backend();
  if (without !== null) pretend().without(without);
  const request = api.request.bind(api);
  api.request = async (req, machine) => {
    asked.push(req);
    if (lookFails && typeof req === "object" && "thread_delete_look" in req) throw new Error("Unknown request.");
    const key = typeof req === "object" ? Object.keys(req)[0] : req;
    const wait = key === undefined ? undefined : held.get(key);
    if (wait !== undefined) await wait;
    return request(req, machine);
  };
  const store = await import("./store");
  const dictation = await import("./dictation");
  const actions = await import("./threadactions");
  // The person, at Octet's own dialog.
  const seen = new Set<number>();
  store.subscribeStore(() => {
    const shown = store.getState().asking;
    if (shown === null || seen.has(shown.id)) return;
    const next = answers[0];
    if (next === undefined) return;
    if (next.look === true && !("check" in shown)) return;
    seen.add(shown.id);
    answers.shift();
    questions.push(shown);
    queueMicrotask(() => store.answerQuestion(shown.id, { yes: next.yes, checked: next.checked === true }));
  });
  await store.start();
  await until(() => store.getState().phase === "ready" && "t1" in store.getState().threads, "the page never was ready");
  await until(() => store.getState().capabilities !== null, "the engine never said what it can do");
  return { store, actions, dictation };
}

const deletes = () =>
  asked.flatMap((req) => (typeof req === "object" && "thread_delete" in req ? [req.thread_delete] : []));

const labels = (page: Page, thread: string) =>
  page.actions
    .threadEntriesOf(page.store.getState(), thread)
    .flatMap((entry) => [entry, ...(entry.children ?? [])])
    .map((entry) => entry.label);

const CLEARS = "This permanently clears conversation history for this thread.";

beforeEach(() => {
  asked = [];
  questions = [];
  answers = [];
  lookFails = false;
  held = new Map();
  vi.stubGlobal("location", { search: "" });
  vi.stubGlobal("window", {});
  vi.stubGlobal("document", { hidden: true });
  vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => undefined, removeItem: () => undefined });
});

describe("the question before a thread is deleted", () => {
  it("is T3 Code's words: the question the title, what is lost under it, Delete in red", async () => {
    const { actions } = await open();
    expect(actions.deleteQuestion("Fix the rounding")).toEqual({
      title: 'Delete thread "Fix the rounding"?',
      body: CLEARS,
      yes: "Delete",
      destroys: true,
    });
    // What the engine says fills in: a folder of its own that holds files, and a copy nobody else uses as a box to tick.
    expect(actions.deleteDetail({ files: 4, worktreeAlone: false }, null)).toEqual({
      detail: "The 4 files in its own folder are deleted too.",
      check: null,
    });
    expect(actions.filesDetail(1)).toBe("The file in its own folder is deleted too.");
    expect(actions.filesDetail(0)).toBeNull();
    expect(actions.deleteDetail({ files: 0, worktreeAlone: true }, "C:\\Users\\sam\\.octet\\worktrees\\t4")).toEqual({
      detail: null,
      check: {
        label: "Delete the worktree too",
        note: "This thread is the only one linked to this worktree: C:\\Users\\sam\\.octet\\worktrees\\t4\nChanges in it that were not committed are lost.",
      },
    });
    expect(actions.worktreeCheck(null).note).toBe(
      "This thread is the only one linked to this worktree.\nChanges in it that were not committed are lost.",
    );
    // The engine could not say: nothing is added.
    expect(actions.deleteDetail(null, null)).toEqual({ detail: null, check: null });
  });
});

describe("deleting a thread", () => {
  it("is offered last in the thread's menu only by an engine that can", async () => {
    let page = await open();
    expect(labels(page, "t5").at(-1)).toBe("Delete");
    expect(labels(page, "t5").at(-2)).toBe("Archive thread");
    page = await open("thread_delete");
    expect(labels(page, "t5")).not.toContain("Delete");
  });

  it("shows the question at once, before the engine has said what goes, and fills that in where it stands", async () => {
    const { store, actions } = await open();
    const look = hold("thread_delete_look");
    const done = actions.askToDelete(store.getState(), "t10");
    // At once: the plain question, nothing waited for.
    expect(store.getState().asking).toMatchObject({ title: 'Delete thread "Ideas for the team offsite"?', body: CLEARS, yes: "Delete" });
    expect(store.getState().asking).not.toHaveProperty("detail");
    await tick(30);
    expect(store.getState().asking?.title).toBe('Delete thread "Ideas for the team offsite"?');
    expect(deletes()).toEqual([]);
    // The engine answers: its line comes into the same question.
    const id = store.getState().asking!.id;
    look();
    await until(() => store.getState().asking?.detail != null, "the detail never came");
    expect(store.getState().asking).toMatchObject({ id, detail: expect.stringMatching(/files in its own folder are deleted too\.$/), check: null });
    // The person answers now.
    store.answerQuestion(id, { yes: true, checked: false });
    expect(await done).toBe(true);
    expect(deletes()).toEqual([{ thread: "t10", worktree: false }]);
  });

  it("takes the thread out of the list the moment the answer is yes, and the engine is asked behind that", async () => {
    const page = await open();
    const { store, actions, dictation } = page;
    store.selectThread("t5");
    await until(() => store.getState().loaded.t5 === true, "the thread never arrived");
    dictation.unsent.set("t5", "half a message");
    store.toast("info", "unrelated");
    expect(store.getState().opened[0]).toBe("t5");

    const engine = hold("thread_delete");
    answers = [{ yes: true }];
    const done = actions.askToDelete(store.getState(), "t5");
    await until(() => deletes().length === 1, "the engine was never asked");
    // The engine has not answered yet: the thread is gone from the list, and the start of a new thread shows.
    expect("t5" in store.getState().threads).toBe(false);
    expect(store.getState().selected).toBeNull();
    expect(questions.map((question) => question.title)).toEqual(['Delete thread "Upgrade to the new payments library"?']);
    engine();
    expect(await done).toBe(true);
    expect(deletes()).toEqual([{ thread: "t5", worktree: false }]);

    const now = store.getState();
    expect("t5" in now.threads).toBe(false);
    expect("t5" in now.transcripts).toBe(false);
    expect("t5" in now.loaded).toBe(false);
    expect("t5" in now.threadGit).toBe(false);
    expect(now.opened).not.toContain("t5");
    expect(dictation.unsent.has("t5")).toBe(false);
    expect(now.selected).toBeNull();
    expect(now.view).toBe("chat");
    // The engine's word comes too, and changes nothing more.
    await tick(30);
    expect("t5" in store.getState().threads).toBe(false);
  });

  it("deletes nothing when the question is answered no (Cancel, Escape or a click outside)", async () => {
    const { store, actions } = await open();
    answers = [{ yes: false, checked: true }];
    expect(await actions.askToDelete(store.getState(), "t5")).toBe(false);
    expect(questions).toHaveLength(1);
    expect(deletes()).toEqual([]);
    expect("t5" in store.getState().threads).toBe(true);
    expect(store.getState().asking).toBeNull();
  });

  it("offers the thread's own copy of the project as an unticked box when nobody else uses it", async () => {
    let { store, actions } = await open();
    answers = [{ yes: true, checked: true, look: true }];
    expect(await actions.askToDelete(store.getState(), "t4")).toBe(true);
    expect(questions).toHaveLength(1);
    expect(questions[0]).toMatchObject({
      title: 'Delete thread "Why are invoices sent twice?"?',
      check: {
        label: "Delete the worktree too",
        note: "This thread is the only one linked to this worktree: C:\\Users\\sam\\.octet\\worktrees\\t4\nChanges in it that were not committed are lost.",
      },
    });
    expect(deletes()).toEqual([{ thread: "t4", worktree: true }]);

    // Left unticked: the thread goes, the copy stays.
    ({ store, actions } = await open());
    asked = [];
    questions = [];
    answers = [{ yes: true, checked: false, look: true }];
    expect(await actions.askToDelete(store.getState(), "t4")).toBe(true);
    expect(questions).toHaveLength(1);
    expect(deletes()).toEqual([{ thread: "t4", worktree: false }]);
    expect("t4" in store.getState().threads).toBe(false);
  });

  it("says that the files of a thread without a project go too", async () => {
    const { store, actions } = await open();
    answers = [{ yes: true, look: true }];
    await actions.askToDelete(store.getState(), "t10");
    expect(questions[0]).toMatchObject({
      title: 'Delete thread "Ideas for the team offsite"?',
      body: CLEARS,
      detail: expect.stringMatching(/^The \d+ files in its own folder are deleted too\.$|^The file in its own folder is deleted too\.$/),
    });
    expect(deletes()).toEqual([{ thread: "t10", worktree: false }]);
  });

  it("keeps the plain question, and the copy, when the engine cannot say what goes", async () => {
    const { store, actions } = await open();
    lookFails = true;
    const done = actions.askToDelete(store.getState(), "t4");
    await tick(30);
    const shown = store.getState().asking!;
    expect(shown.check ?? null).toBeNull();
    expect(shown.detail ?? null).toBeNull();
    store.answerQuestion(shown.id, { yes: true, checked: true });
    expect(await done).toBe(true);
    // No box was shown, so nothing can have been ticked: the copy stays.
    expect(deletes()).toEqual([{ thread: "t4", worktree: false }]);
  });

  it("takes the thread's sub-agents with it", async () => {
    const { store, actions } = await open();
    expect(store.getState().threads.t2?.meta.parent).toBe("t1");
    answers = [{ yes: true }];
    await actions.askToDelete(store.getState(), "t1");
    expect("t1" in store.getState().threads).toBe(false);
    expect("t2" in store.getState().threads).toBe(false);
  });

  it("puts the thread back where it was when the engine refuses, and gives the engine's sentence", async () => {
    const { store, actions } = await open();
    const before = store.getState().threads.t5;
    pretend().refuseDelete(true);
    const engine = hold("thread_delete");
    answers = [{ yes: true }];
    const done = actions.askToDelete(store.getState(), "t5");
    await until(() => deletes().length === 1, "the engine was never asked");
    expect("t5" in store.getState().threads).toBe(false);
    engine();
    expect(await done).toBe(false);
    expect(store.getState().toasts.at(-1)).toMatchObject({
      kind: "error",
      title: "Could not delete the thread.",
      text: "The thread's folder is open in another program.",
    });
    // Back as it was: the list puts it where it was by its own order.
    expect(store.getState().threads.t5?.meta.title).toBe(before?.meta.title);
    expect(store.getState().threads.t5?.meta.created_at).toBe(before?.meta.created_at);
  });

  it("is heard of when it happens in another window or on another device", async () => {
    const { store } = await open();
    store.selectThread("t6");
    await until(() => store.getState().loaded.t6 === true, "the thread never arrived");
    pretend().deletedElsewhere("t6");
    await until(() => !("t6" in store.getState().threads), "the deleted thread stayed");
    expect("t6" in store.getState().transcripts).toBe(false);
    expect(store.getState().selected).toBeNull();
    // A thread that was not on screen leaves the list, and what is on screen stays.
    store.selectThread("t5");
    pretend().deletedElsewhere("t8");
    await until(() => !("t8" in store.getState().threads), "the deleted thread stayed");
    expect(store.getState().selected).toBe("t5");
  });

  it("is offered for an archived thread found by a search, and deletes it", async () => {
    const { store, actions } = await open();
    store.openHit({ thread: "t7", seq: null });
    await until(() => store.getState().threads.t7?.meta.archived === true, "the archived thread never arrived");
    const entries = actions.threadEntriesOf(store.getState(), "t7");
    expect(entries.at(-2)).toMatchObject({ id: "unarchive", separatorBefore: true });
    expect(entries.at(-1)).toMatchObject({ id: "delete" });
    expect(entries.map((entry) => entry.id)).not.toContain("archive");
    answers = [{ yes: true }];
    expect(await actions.askToDelete(store.getState(), "t7")).toBe(true);
    expect(deletes()).toEqual([{ thread: "t7", worktree: false }]);
    expect("t7" in store.getState().threads).toBe(false);
    expect(store.getState().selected).toBeNull();
  });

  it("can unarchive an archived thread from its menu", async () => {
    const { store, actions } = await open();
    store.openHit({ thread: "t7", seq: null });
    await until(() => store.getState().threads.t7?.meta.archived === true, "the archived thread never arrived");
    actions.runThreadAction(store.getState(), "t7", "unarchive");
    await until(() => store.getState().threads.t7?.meta.archived === false, "the thread was never unarchived");
    const entries = actions.threadEntriesOf(store.getState(), "t7");
    expect(entries.map((entry) => entry.id)).toContain("archive");
    expect(entries.map((entry) => entry.id)).not.toContain("unarchive");
  });
});
