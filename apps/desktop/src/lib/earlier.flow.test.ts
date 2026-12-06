// The earlier list of the page (stage 7 Q-b), through the store against the
// stand-in: one step of a thread in the Changes pane, a queued message
// changed (and refused), a held queue let go, a new conversation and its
// line, a large paste that goes as a file, a message put aside and brought
// back, the command palette across computers, a device that may only look,
// and engines without each capability. The screens are drawn into text (no
// browser here).

import { describe, expect, it, vi } from "vitest";

import { ASIDE_CHIP } from "./aside";
import { CLEAR_CHOICE, CLEAR_TEXT, CLEAR_TITLE } from "./commands";
import { kindOf, openWithOthers, switches, tick, until, type Page } from "./others.fixture";
import { openPhone, phoneSwitches, type PhonePage } from "./phone.fixture";
import { ACTIONS_ACT_ON_ALL, WHOLE_THREAD } from "./steps";
import { CLEARED_DIVIDER } from "./transcript";
import { CLEARED_TEXT } from "./types";

vi.setConfig({ testTimeout: 20_000 });

interface EarlierSwitches {
  held(thread?: string): string;
  refuseEdit(on: boolean): string;
  refuseClear(on: boolean): string;
  without(capability: string | null): string;
}
const pretend = () => (globalThis as unknown as { octetMock: EarlierSwitches }).octetMock;

const ALREADY_SENT = "That message has already been sent, so it can no longer be changed.";
const NO_RECORDS_START = "Octet did not record this thread's files before each message";

/** The page as HTML (a first paint), and what a person reads of it: its text, and what hovering and a screen reader say. */
async function draw(element?: () => Promise<unknown>): Promise<{ html: string; text: string }> {
  vi.stubGlobal("self", globalThis);
  // (What the page asks of a browser's elements while it draws a dialog.)
  vi.stubGlobal("HTMLElement", class {});
  const React = await import("react");
  const { renderToString } = await import("react-dom/server");
  const made = element ? await element() : React.createElement((await import("../App")).App);
  const html = renderToString(made as Parameters<typeof renderToString>[0]);
  const said = [...html.matchAll(/\b(?:title|aria-label|placeholder|alt|value)="([^"]*)"/g)].map((match) => match[1]);
  const text = [html.replace(/<!-- -->/g, "").replace(/<[^>]+>/g, " "), ...said]
    .join(" ")
    .replace(/&#x27;/g, "'")
    .replace(/&quot;/g, '"')
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/\s+/g, " ");
  return { html, text };
}

/** The Changes pane of a thread, as it draws with the engine's answer for the whole thread. */
async function pane(page: Page | PhonePage, thread: string) {
  const React = await import("react");
  const { ReviewPane } = await import("../components/ReviewPane");
  const diff = await page.store.loadDiff(thread);
  const snapshot = page.store.getState().threads[thread]!;
  return draw(async () =>
    React.createElement(ReviewPane, { thread: snapshot, review: { diff, loading: false, error: null, reload: () => undefined }, onClose: () => undefined }),
  );
}

async function open(page: Page | PhonePage, thread: string): Promise<void> {
  page.store.selectThread(thread, true);
  await until(() => page.store.getState().loaded[thread] === true, `${thread} was never loaded`);
  await tick(30);
}

/** Wait until the page has read anew what the engine can do (after `without`). */
async function capabilities(page: Page, wanted: (listed: readonly string[]) => boolean): Promise<void> {
  await until(() => {
    const listed = page.store.getState().capabilities;
    return page.store.getState().phase === "ready" && listed !== null && wanted(listed);
  }, "the capabilities never changed");
  await tick(30);
}

/** A reader of files as the browser has one. */
function readFiles(): void {
  vi.stubGlobal(
    "FileReader",
    class {
      result: string | null = null;
      onload: (() => void) | null = null;
      onerror: (() => void) | null = null;
      readAsDataURL(blob: Blob) {
        void blob.arrayBuffer().then((bytes) => {
          let binary = "";
          for (const byte of new Uint8Array(bytes)) binary += String.fromCharCode(byte);
          this.result = `data:${blob.type};base64,${btoa(binary)}`;
          this.onload?.();
        });
      }
    },
  );
}

describe("what changed in one step", () => {
  it("lists the steps, asks for one with from and to, and shows only its files", async () => {
    const page = await openWithOthers();
    const { store } = page;
    await open(page, "t4");
    const whole = await pane(page, "t4");
    expect(whole.text).toContain(WHOLE_THREAD);
    expect(whole.text).toMatch(/Step 1 · Why are invoices sent twice\? · [^·]+ · nothing changed/);
    // (Its first line only, cut to about fifty characters.)
    expect(whole.text).toMatch(/Step 2 · Fix it so that a slow answer does not send the ma… · /);
    expect(whole.text).toMatch(/Step 3 · Update the docs to match\./);
    // The whole thread is shown at first, as before.
    expect(whole.html).toMatch(/<option value="" selected="">Whole thread<\/option>/);
    expect(whole.text).toContain("4 files changed");
    expect(whole.text).not.toContain(ACTIONS_ACT_ON_ALL);

    await store.chooseStep("t4", 4);
    const asked = page.asked.filter(({ req }) => kindOf(req) === "diff").map(({ req }) => (req as { diff: unknown }).diff);
    expect(asked).toContainEqual({ thread: "t4", from: 4, to: 4 });
    expect(store.getState().stepShown.t4?.diff?.files.map((file) => file.path)).toEqual([
      "src/mail/idempotency.ts",
      "src/mail/sendInvoice.ts",
      "src/mail/legacyRetry.ts",
    ]);
    const second = await pane(page, "t4");
    expect(second.html).toMatch(/<option value="4" selected="">Step 2/);
    expect(second.text).toContain("3 files changed in step 2");
    expect(second.text).toContain("src/mail/sendInvoice.ts");
    expect(second.text).not.toContain("docs/sending-invoices.md");
    // Commit, Push and Pull request still act on everything: said in one quiet line.
    expect(second.text).toContain(ACTIONS_ACT_ON_ALL);

    // The step that changed nothing says so.
    await store.chooseStep("t4", 0);
    const first = await pane(page, "t4");
    expect(first.text).toContain("Nothing changed in step 1.");
    expect(first.html).toContain('class="review-step-empty"');

    // Back to the whole thread.
    await store.chooseStep("t4", null);
    expect(store.getState().stepShown.t4).toBeUndefined();
    expect((await pane(page, "t4")).text).toContain("4 files changed");
  });

  it("says in a quiet sentence why a thread without records has no steps", async () => {
    const page = await openWithOthers();
    await open(page, "t5");
    const drawn = await pane(page, "t5");
    expect(drawn.text).toContain(NO_RECORDS_START);
    expect(drawn.text).not.toContain(WHOLE_THREAD);
    expect(drawn.html).toContain('class="review-why review-no-steps"');
  });

  it("is as before on a computer whose engine cannot say, and for a device that may only look", async () => {
    const page = await openWithOthers();
    // Server's engine does not list `step_changes`.
    expect(page.store.canSteps(page.store.getState(), "s2")).toBe(false);
    await open(page, "s2");
    const drawn = await pane(page, "s2");
    expect(drawn.text).not.toContain(WHOLE_THREAD);
    expect(drawn.text).not.toContain(NO_RECORDS_START);
    expect(page.asked.filter(({ req }) => kindOf(req) === "diff" && "from" in (req as { diff: object }).diff)).toEqual([]);
  });
});

describe("the queue", () => {
  it("changes a queued message in place, and shows the engine's refusal at that message", async () => {
    const page = await openWithOthers();
    const { store } = page;
    await open(page, "t3");
    const before = await draw();
    // A pencil at each queued message.
    expect(before.html.match(/aria-label="Change this message before it is sent"/g)?.length).toBe(2);

    expect(await store.editQueued("t3", 1, "Keep the contrast at 4.5 to 1 at least")).toBeNull();
    await until(() => store.getState().threads.t3!.queue[0]!.text === "Keep the contrast at 4.5 to 1 at least", "the change never arrived");
    expect(page.asked.map(({ req }) => req)).toContainEqual({
      edit_queued: { thread: "t3", queue_id: 1, text: "Keep the contrast at 4.5 to 1 at least" },
    });

    pretend().refuseEdit(true);
    expect(await store.editQueued("t3", 2, "Something else")).toBe(ALREADY_SENT);
    expect(store.getState().queueRefusals.t3).toEqual({ id: 2, text: ALREADY_SENT });
    // The text stays as it was, and the refusal is at that message.
    expect(store.getState().threads.t3!.queue[1]!.text).toBe("Make it look like this mock-up");
    const after = await draw();
    expect(after.html).toMatch(/Make it look like this mock-up[\s\S]*?class="queued-refusal"[\s\S]*?That message has already been sent/);
    store.dismissQueueRefusal("t3");
    expect((await draw()).text).not.toContain(ALREADY_SENT);
  });

  it("says when it is held, and Resume lets it go on, the first message first", async () => {
    const page = await openWithOthers();
    const { store } = page;
    await open(page, "t3");
    expect((await draw()).text).not.toContain("Held — not sent");
    pretend().held("t3");
    await until(() => store.getState().threads.t3?.queue_held === true, "the queue was never held");
    expect(store.queueHeld(store.getState(), "t3")).toBe(true);
    const held = await draw();
    expect(held.text).toContain("Held — not sent");
    expect(held.html).toMatch(/class="queue-held"[\s\S]*?Resume/);

    store.resumeQueue("t3");
    await until(() => page.said("t3").includes("user: Also make sure the buttons keep enough contrast"), "the first message never went");
    expect(page.asked.map(({ req }) => req)).toContainEqual({ resume_queue: { thread: "t3" } });
    expect(store.getState().threads.t3!.queue.map((message) => message.id)).toEqual([2]);
    expect((await draw()).text).not.toContain("Held — not sent");

    // Stopping it again holds what is left.
    store.interrupt("t3");
    await until(() => store.getState().threads.t3?.queue_held === true, "the stop did not hold the queue");
    expect((await draw()).text).toContain("Held — not sent");
  });
});

describe("a new conversation here", () => {
  it("asks first from the thread menu, then the AI starts again and the conversation shows where", async () => {
    const page = await openWithOthers();
    const { store } = page;
    await open(page, "t4");
    store.askToClear("t4");
    const asking = await draw();
    expect(asking.text).toContain(CLEAR_TITLE);
    expect(asking.text).toContain(CLEAR_TEXT);

    expect(await store.clearConversation("t4")).toBe(true);
    expect(store.getState().clearing).toBeNull();
    await until(() => store.getState().transcripts.t4!.items.some((item) => item.type === "cleared"), "the line never came");
    const after = await draw();
    expect(after.text).toContain(CLEARED_DIVIDER);
    expect(after.text).not.toContain(CLEARED_TEXT);
    expect(after.text).not.toContain(CLEAR_TITLE);
    // What was said above stays.
    expect(page.said("t4")).toContain("user: Why are invoices sent twice?");
  });

  it("shows the engine's refusal as it comes", async () => {
    const page = await openWithOthers();
    const { store } = page;
    await open(page, "t4");
    pretend().refuseClear(true);
    expect(await store.clearConversation("t4")).toBe(false);
    expect(store.getState().toasts.map((toast) => toast.text)).toContain("Wait until the AI has finished, or stop it first.");
    expect(store.getState().transcripts.t4!.items.some((item) => item.type === "cleared")).toBe(false);
  });

  it("is in the palette for the thread on screen, and asks the same question", async () => {
    const page = await openWithOthers();
    const { store } = page;
    await open(page, "t4");
    const { actionEntries } = await import("../components/Palette");
    const entry = actionEntries(store.getState()).find((candidate) => candidate.title === CLEAR_CHOICE);
    expect(entry).toBeDefined();
    entry!.run();
    expect(store.getState().clearing).toBe("t4");
  });
});

describe("a large paste", () => {
  it("goes with the message as a text file, says so, and Undo puts the text in the box", async () => {
    const page = await openWithOthers();
    const { store } = page;
    readFiles();
    await open(page, "t4");
    const log = "error: retry\n".repeat(3000);
    expect(await store.attachPastedText("t4", log, log.length)).toBe(true);
    expect(store.getState().attached.t4?.map((file) => file.name)).toEqual(["pasted-1.txt"]);
    expect(store.pastedNow(store.getState(), "t4")?.name).toBe("pasted-1.txt");
    const drawn = await draw();
    expect(drawn.text).toContain("The pasted text (38 KB) goes with the message as pasted-1.txt.");
    expect(drawn.text).toContain("Undo");

    expect(store.undoPaste("t4")).toBe(log);
    expect(store.getState().attached.t4 ?? []).toEqual([]);
    expect(store.pastedNow(store.getState(), "t4")).toBeNull();
    expect((await draw()).text).not.toContain("goes with the message as");
  });

  it("goes as a file on a phone too, to the computer the thread is on", async () => {
    const page = await openPhone();
    const { store } = page;
    readFiles();
    await open(page, "s2");
    const big = "x".repeat(40_000);
    expect(await store.attachPastedText("s2", big, big.length)).toBe(true);
    await until(() => page.attached.length > 0, "nothing was sent to the computer");
    expect(page.attached[0]!.files[0]).toMatchObject({ name: "pasted-1.txt" });
    expect(store.pastedNow(store.getState(), "s2")?.name).toBe("pasted-1.txt");
  });
});

describe("a message put aside", () => {
  it("is put aside with its files, kept while other threads are looked at, and brought back", async () => {
    const page = await openWithOthers();
    const { store } = page;
    readFiles();
    await open(page, "t4");
    await store.attachData("t4", [new File(["a"], "notes.txt", { type: "text/plain" })]);
    await until(() => (store.getState().attached.t4 ?? []).length === 1, "the file was never attached");

    expect(store.putAside("t4", "Half a thought about retries")).toBe(true);
    expect(store.getState().attached.t4).toBeUndefined();
    expect(store.getState().asides.t4?.text).toBe("Half a thought about retries");
    expect(store.getState().asides.t4?.attachments.map((file) => file.name)).toEqual(["notes.txt"]);
    expect((await draw()).text).toContain(ASIDE_CHIP);
    // One per thread.
    expect(store.putAside("t4", "Another")).toBe(false);
    expect(store.putAside("t4", "  ")).toBe(false);

    // Kept while another thread is on screen; never shown there.
    await open(page, "t1");
    expect((await draw()).text).not.toContain(ASIDE_CHIP);
    await open(page, "t4");
    expect((await draw()).text).toContain(ASIDE_CHIP);

    // Brought back into an empty box.
    const back = store.bringBack("t4", "");
    expect(back?.text).toBe("Half a thought about retries");
    expect(store.getState().asides.t4).toBeUndefined();
    expect(store.getState().attached.t4?.map((file) => file.name)).toEqual(["notes.txt"]);
    // It was never sent by itself.
    expect(page.asked.some(({ req }) => JSON.stringify(req).includes("Half a thought"))).toBe(false);
  });

  it("swaps with what the box has, so nothing is lost", async () => {
    const page = await openWithOthers();
    const { store } = page;
    await open(page, "t4");
    expect(store.putAside("t4", "First")).toBe(true);
    const back = store.bringBack("t4", "Second");
    expect(back?.text).toBe("First");
    expect(store.getState().asides.t4?.text).toBe("Second");
    expect(store.bringBack("t1", "")).toBeNull();
  });
});

describe("the command palette", () => {
  it("lists every computer's threads, opens one on another computer, and runs an action", async () => {
    const page = await openWithOthers();
    const { store } = page;
    await open(page, "t4");
    const { actionEntries, threadEntries } = await import("../components/Palette");
    const threads = threadEntries(store.getState());
    // The thread opened last comes first.
    expect(threads[0]).toMatchObject({ id: "thread:t4", title: "Why are invoices sent twice?" });
    const there = threads.find((entry) => entry.id === "thread:s2");
    expect(there?.detail).toMatch(/Server/);
    there!.run();
    expect(store.getState().selected).toBe("s2");
    await until(() => store.getState().loaded.s2 === true, "s2 was never loaded");

    // An action: Settings → General.
    const settings = actionEntries(store.getState()).find((entry) => entry.title === "Settings: General");
    settings!.run();
    expect(store.getState().view).toBe("settings");
    expect(store.getState().settingsTab).toBe("general");

    // Drawn: the field, and what it lists.
    store.showPalette(true);
    const drawn = await draw();
    expect(drawn.text).toContain("Go to a thread, or do something");
    expect(drawn.html).toContain('role="listbox"');
    expect(drawn.text).toContain("Rebuild the search index");
    store.showPalette(false);
    expect((await draw()).html).not.toContain('class="palette"');
  });

  it("offers a device that may only look nothing that changes a thread", async () => {
    const page = await openWithOthers();
    const { store } = page;
    switches().rights("look");
    await until(() => store.getState().connect?.rights === "look", "the rights never changed");
    await open(page, "s2");
    const { actionEntries } = await import("../components/Palette");
    const titles = actionEntries(store.getState()).map((entry) => entry.title);
    for (const acting of ["Stop the AI", "Free up the AI's memory", CLEAR_CHOICE, "Fork this thread", "Archive this thread", "Show the terminals"]) {
      expect(titles).not.toContain(acting);
    }
    expect(titles).toContain("Settings: General");
    // Nor the question, should it be asked.
    store.askToClear("s2");
    expect((await draw()).text).not.toContain(CLEAR_TITLE);
  });

  it("starts nothing on a phone that may only look, nor changes a computer's thread", async () => {
    const page = await openPhone();
    const { store } = page;
    phoneSwitches().rights("look");
    await until(() => store.getState().connect?.rights === "look", "the rights never changed");
    // A thread of the PC (not of the computer that stands in for the phone).
    expect(store.getState().home.t4).toBeDefined();
    await open(page, "t4");
    const { actionEntries } = await import("../components/Palette");
    const titles = actionEntries(store.getState()).map((entry) => entry.title);
    expect(titles).not.toContain("New thread");
    expect(titles.some((title) => title.startsWith("New thread in"))).toBe(false);
    expect(titles).not.toContain("Archive this thread");
  });
});

describe("an engine without each capability", () => {
  it("offers no step choice, no held queue, no pencil and no new conversation", async () => {
    const page = await openWithOthers();
    const { store } = page;
    for (const name of ["step_changes", "queue_held", "queue_edit", "clear"]) pretend().without(name);
    await capabilities(page, (listed) => !listed.includes("clear") && !listed.includes("step_changes"));
    await open(page, "t4");
    expect(store.canSteps(store.getState(), "t4")).toBe(false);
    expect((await pane(page, "t4")).text).not.toContain(WHOLE_THREAD);

    const { actionEntries } = await import("../components/Palette");
    expect(actionEntries(store.getState()).map((entry) => entry.title)).not.toContain(CLEAR_CHOICE);
    store.askToClear("t4");
    expect((await draw()).text).not.toContain(CLEAR_TITLE);
    store.askToClear(null);

    await open(page, "t3");
    const drawn = await draw();
    expect(drawn.text).toContain("Also make sure the buttons keep enough contrast");
    expect(drawn.text).not.toContain("Change this message before it is sent");
    // A stop leaves the queue as before: not held.
    store.interrupt("t3");
    await until(() => store.getState().threads.t3?.meta.status === "idle", "t3 never stopped");
    expect(store.getState().threads.t3!.queue_held).not.toBe(true);
    expect((await draw()).text).not.toContain("Held — not sent");

    pretend().without(null);
    await capabilities(page, (listed) => listed.includes("clear"));
    expect(store.canSteps(store.getState(), "t4")).toBe(true);
  });
});
