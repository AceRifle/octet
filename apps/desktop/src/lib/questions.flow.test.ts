// The AI's questions with choices (capability `questions`), as the page does
// them against the stand-in engine: the drawer over the message box (its
// header row, the options with their keys and previews, the box's placeholder
// and the button's words), one question answered by a click and by a digit
// with the 200 ms move, three questions with the count, Next question and
// Submit answers, several chosen, typing that un-chooses, a question without
// options, one that takes only its options, the ×, the engine's refusal, a
// device that may only look, the rows of closed questions, the thread's mark
// in the list, Stop, and an engine from before. The screens are drawn into
// text (no browser here).

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { openPhone, phoneSwitches } from "./phone.fixture";
import { ANSWER_ELSEWHERE, buttonWords, canPress, DISMISS, progressOf } from "./questions";
import type { Item } from "./transcript";
import type { Request, ThreadSnapshot } from "./types";

vi.setConfig({ testTimeout: 20_000 });

type Store = typeof import("./store");
type Switches = {
  without: (name: string | null) => void;
  questionAsks: (id?: string, request?: string) => string;
  answeredElsewhere: (id?: string) => string;
  programGoes: (id?: string) => string;
  questionMarks: (on?: boolean) => string;
};

const tick = (ms = 0) => new Promise<void>((resolve) => setTimeout(resolve, ms));

async function until(what: () => boolean, why: string): Promise<void> {
  for (let waited = 0; waited < 8000; waited += 10) {
    if (what()) return;
    await tick(10);
  }
  throw new Error(`Waited in vain: ${why}`);
}

const pretend = () => (globalThis as unknown as { octetMock: Switches }).octetMock;

/** Every request the page sent the engine. */
let asked: Request[];

/** The page opened anew; `without`: a capability the engine lacks; `before`: what is so before the page starts. */
async function open(without: string | null = null, before: () => void = () => undefined): Promise<Store> {
  vi.resetModules();
  await import("./mock");
  const bridge = await import("./bridge");
  const api = await bridge.backend();
  if (without !== null) pretend().without(without);
  before();
  const request = api.request.bind(api);
  api.request = async (req, machine) => {
    asked.push(req);
    return request(req, machine);
  };
  const store = await import("./store");
  await store.start();
  await until(() => store.getState().phase === "ready", "the page never was ready");
  await until(() => store.getState().capabilities !== null, "the engine never said what it can do");
  return store;
}

/** The thread opened, its history there. */
async function opened(store: Store, thread: string): Promise<void> {
  store.selectThread(thread, true);
  await until(() => store.getState().loaded[thread] === true, `${thread} was never loaded`);
  await tick(30);
}

/** The page, or one piece of it, as HTML (a first paint), and what a person reads of it, hovering and a screen reader included. */
async function draw(element?: () => Promise<unknown>): Promise<{ html: string; text: string }> {
  vi.stubGlobal("self", globalThis);
  const React = await import("react");
  const { renderToString } = await import("react-dom/server");
  const made = element ? await element() : React.createElement((await import("../App")).App);
  const html = renderToString(made as Parameters<typeof renderToString>[0])
    .replace(/&#x27;/g, "'")
    .replace(/&quot;/g, '"')
    .replace(/&amp;/g, "&");
  const said = [...html.matchAll(/\b(?:title|aria-label|placeholder)="([^"]*)"/g)].map((match) => match[1]);
  const text = [html.replace(/<!-- -->/g, "").replace(/<[^>]+>/g, " "), ...said]
    .join(" ")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/\s+/g, " ");
  return { html, text };
}

const panelOf = (html: string) => html.match(/<section class="question-panel"[\s\S]*?<\/section>/)?.[0] ?? "";
const words = (html: string) => html.replace(/<!-- -->/g, "").replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim();

/** The panel alone (`_store`: the page it is drawn from, for the reader of the test). */
async function panel(_store: Store, thread: string, answerable = true, why: string | null = null) {
  return draw(async () => {
    const React = await import("react");
    const { QuestionPanel } = await import("../components/QuestionPanel");
    return React.createElement(QuestionPanel, { thread, answerable, why });
  });
}

async function composer(store: Store, thread: string) {
  return draw(async () => {
    const React = await import("react");
    const { Composer } = await import("../components/Composer");
    return React.createElement(Composer, { thread: store.getState().threads[thread]! });
  });
}

/** The answer button (and Previous), as the message box's foot draws them for the question shown. */
async function actions(store: Store, thread: string) {
  const open = store.questionOf(store.getState(), thread)!;
  const draft = store.questionDraftOf(store.getState(), thread);
  const progress = progressOf(open.questions, draft)!;
  const sending = draft?.sending === true;
  return draw(async () => {
    const React = await import("react");
    const { AnswerActions } = await import("../components/Composer");
    return React.createElement(AnswerActions, {
      thread,
      index: progress.index,
      words: buttonWords(progress, sending),
      enabled: canPress(progress, sending),
      sending,
    });
  });
}

/** The answer button as drawn: its words and whether it can be pressed. */
function sendButton(html: string): { words: string; on: boolean } | null {
  const found = html.match(/<button type="button" class="answer-send"[^>]*>([\s\S]*?)<\/button>/);
  if (found === null) return null;
  return { words: words(found[1]!), on: !/\sdisabled=""/.test(found[0]) };
}

const answers = () => asked.filter((req) => typeof req === "object" && "answer" in req);
const openId = (store: Store, thread = "t16") => store.questionOf(store.getState(), thread)?.id ?? null;
const draftOf = (store: Store, thread = "t16") => store.questionDraftOf(store.getState(), thread);
const questionItems = (store: Store, thread: string) =>
  (store.getState().transcripts[thread]?.items ?? []).filter((item): item is Extract<Item, { type: "question" }> => item.type === "question");

/** The first request answered by choosing SQLite: then the three questions are shown. */
async function pastTheFirst(store: Store): Promise<void> {
  store.chooseOption("t16", "SQLite");
  await until(() => openId(store) === "q-first-version", "the first request was never answered");
}

beforeEach(() => {
  asked = [];
  vi.stubGlobal("location", { search: "" });
  vi.stubGlobal("window", {});
  vi.stubGlobal("document", { hidden: true, getElementById: () => null });
  vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => undefined, removeItem: () => undefined });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("the panel over the message box", () => {
  it("shows the oldest open request: its header, the question, the options with descriptions, keys and preview, and the ×", async () => {
    const store = await open();
    await opened(store, "t16");
    expect(store.getState().transcripts.t16!.asking.map((request) => request.id)).toEqual(["q-database", "q-first-version"]);
    const { html, text } = await draw();
    const drawer = panelOf(html);
    expect(drawer).toContain('aria-label="The AI\'s question"');
    expect(drawer).toContain('data-question="q-database"');
    expect(words(drawer)).toContain(
      "Database Which database should the app use? SQLite One file, nothing to run. 1 Postgres A server of its own. 2 Runs beside the app: docker run -p 5432:5432 postgres:17 MySQL What the hosting company offers. 3",
    );
    // One question: no count. The × and the fold, by their words.
    expect(drawer).not.toContain("question-count");
    expect(drawer).toContain(`title="${DISMISS}"`);
    expect(drawer).toContain('title="Hide the question and its options"');
    expect(drawer.match(/class="question-radio "/g)).toHaveLength(3);
    expect(drawer).toContain("<kbd>1</kbd>");
    // The box: T3 Code's placeholder, the answer button off until something is chosen, no send button, no attach, no "…".
    expect(text).toContain('Type your own answer, or leave this blank to use the selected option');
    expect(sendButton(html)).toEqual({ words: "Submit answer", on: false });
    expect(html).not.toContain("round round-send");
    expect(html).not.toContain("composer-attach");
    expect(html).toMatch(/class="composer +composer-answering"/);
    // The open question is not drawn in the conversation itself.
    expect(html).not.toContain("item-question");
  });

  it("one question by a click: chosen at once, sent 200 ms later, Submitting... meanwhile, then the next request", async () => {
    const store = await open();
    await opened(store, "t16");
    store.chooseOption("t16", "Postgres");
    const chosen = await panel(store, "t16");
    expect(chosen.html).toMatch(/<button type="button" class="question-option question-option-on" aria-pressed="true"[^>]*>[\s\S]*?Postgres/);
    expect(sendButton((await actions(store, "t16")).html)).toEqual({ words: "Submit answer", on: true });
    await tick(120);
    expect(answers()).toEqual([]);
    await until(() => answers().length === 1, "the answer never went");
    expect(answers()).toEqual([{ answer: { thread: "t16", question_id: "q-database", answers: [{ id: "q1", labels: ["Postgres"], text: "" }], dismissed: false } }]);
    expect(draftOf(store)?.sending).toBe(true);
    const sending = await actions(store, "t16");
    expect(sendButton(sending.html)).toEqual({ words: "Submitting...", on: false });
    expect(panelOf((await panel(store, "t16")).html)).toMatch(/class="question-option question-option-on" aria-pressed="true" disabled=""/);
    await until(() => openId(store) === "q-first-version", "the next request was never shown");
    expect(questionItems(store, "t16")[0]!.resolved).toEqual({ answers: [{ id: "q1", labels: ["Postgres"], text: "" }], dismissed: false });
  });

  it("one question by a digit: 3 chooses MySQL; a digit in a field, with a modifier or past the options is left alone", async () => {
    const store = await open();
    await opened(store, "t16");
    expect(store.pressQuestionKey("t16", { key: "3", inField: true })).toBe(false);
    expect(store.pressQuestionKey("t16", { key: "3", ctrlKey: true })).toBe(false);
    expect(store.pressQuestionKey("t16", { key: "4" })).toBe(false);
    expect(draftOf(store)).toBeUndefined();
    expect(store.pressQuestionKey("t16", { key: "3" })).toBe(true);
    expect(draftOf(store)?.answers.q1).toEqual({ labels: ["MySQL"], text: "" });
    await until(() => answers().length === 1, "the answer never went");
    expect(answers()[0]).toEqual({ answer: { thread: "t16", question_id: "q-database", answers: [{ id: "q1", labels: ["MySQL"], text: "" }], dismissed: false } });
  });

  it("typing un-chooses a single choice, so it does not move on; the typed answer is sent by the button", async () => {
    const store = await open();
    await opened(store, "t16");
    store.chooseOption("t16", "SQLite");
    store.typeAnswer("t16", "DuckDB");
    await tick(300);
    expect(answers()).toEqual([]);
    const shown = panelOf((await panel(store, "t16")).html);
    expect(shown).not.toContain("question-option-on");
    const { html } = await composer(store, "t16");
    expect(html).toMatch(/<textarea[^>]*>DuckDB<\/textarea>/);
    expect(sendButton(html)).toEqual({ words: "Submit answer", on: true });
    expect(await store.advanceQuestion("t16")).toBeNull();
    expect(answers()).toEqual([{ answer: { thread: "t16", question_id: "q-database", answers: [{ id: "q1", labels: [], text: "DuckDB" }], dismissed: false } }]);
    await until(() => openId(store) === "q-first-version", "the next request was never shown");
  });

  it("three questions: the count, several chosen beside typed text, Next question, a typed one, one that takes only its options, then Submit answers", async () => {
    const store = await open();
    await opened(store, "t16");
    await pastTheFirst(store);
    asked = [];

    // 1/3: several may be chosen; nothing moves on by itself.
    let shown = await composer(store, "t16");
    let drawer = panelOf(shown.html);
    expect(words(drawer)).toContain("Features 1/3");
    expect(drawer.match(/class="question-check "/g)).toHaveLength(3);
    expect(words(drawer)).toContain("Which features should the first version have?");
    expect(drawer).toContain("<strong>first version</strong>");
    expect(sendButton(shown.html)).toEqual({ words: "Next question", on: false });
    expect(shown.html).not.toContain("answer-previous");
    store.chooseOption("t16", "Recurring bookings");
    store.chooseOption("t16", "Calendar view");
    store.typeAnswer("t16", "Room photos");
    await tick(300);
    expect(draftOf(store)?.index).toBe(0);
    drawer = panelOf((await panel(store, "t16")).html);
    expect(drawer.match(/question-check question-check-on/g)).toHaveLength(2);
    expect(sendButton((await actions(store, "t16")).html)).toEqual({ words: "Next question", on: true });
    expect(await store.advanceQuestion("t16")).toBeNull();
    expect(answers()).toEqual([]);

    // 2/3: no options, typed only; Previous is there.
    shown = await composer(store, "t16");
    drawer = panelOf(shown.html);
    expect(words(drawer)).toContain("Name 2/3 What should the app be called?");
    expect(drawer).not.toContain("question-options");
    expect(shown.html).toContain('placeholder="Type your answer"');
    expect(shown.html).toMatch(/<button type="button" class="[^"]*answer-previous[^"]*" title="Previous question"[^>]*>[\s\S]*?Previous/);
    expect(sendButton(shown.html)).toEqual({ words: "Next question", on: false });
    store.typeAnswer("t16", "Room booker");
    expect(await store.advanceQuestion("t16")).toBeNull();

    // 3/3: only its options; the box takes no typing.
    shown = await composer(store, "t16");
    expect(words(panelOf(shown.html))).toContain("Sign-in 3/3 How do people sign in?");
    expect(shown.html).toMatch(/<textarea[^>]*disabled=""[^>]*placeholder="Choose an option above"/);
    expect(shown.html).not.toContain("composer-mic");
    expect(sendButton(shown.html)).toEqual({ words: "Submit answers", on: false });
    store.typeAnswer("t16", "Magic links");
    expect(draftOf(store)?.answers.q3).toBeUndefined();
    // Back and forth keeps what was given.
    store.previousQuestion("t16");
    expect(draftOf(store)?.index).toBe(1);
    expect((await composer(store, "t16")).html).toMatch(/<textarea[^>]*>Room booker<\/textarea>/);
    expect(await store.advanceQuestion("t16")).toBeNull();
    // A single choice on the last question sends them all, 200 ms later.
    store.chooseOption("t16", "Company accounts");
    await until(() => answers().length === 1, "the answers never went");
    expect(answers()).toEqual([
      {
        answer: {
          thread: "t16",
          question_id: "q-first-version",
          answers: [
            { id: "q1", labels: ["Calendar view", "Recurring bookings"], text: "Room photos" },
            { id: "q2", labels: [], text: "Room booker" },
            { id: "q3", labels: ["Company accounts"], text: "" },
          ],
          dismissed: false,
        },
      },
    ]);
    await until(() => openId(store) === null, "the question never closed");
    // Nothing waits any more: the panel goes, the box is the message box again, and the AI goes on.
    const after = await composer(store, "t16");
    expect(after.html).not.toContain("question-panel");
    expect(after.html).not.toContain("composer-answering");
    await until(() => store.getState().threads.t16!.meta.status === "running", "the AI never went on");
  });

  it("the ×: closed without an answer, the next request shown; the row says so", async () => {
    const store = await open();
    await opened(store, "t16");
    store.chooseOption("t16", "SQLite");
    expect(await store.dismissQuestion("t16")).toBeNull();
    expect(answers()).toEqual([{ answer: { thread: "t16", question_id: "q-database", answers: [], dismissed: true } }]);
    await until(() => openId(store) === "q-first-version", "the next request was never shown");
    await tick(300);
    // The single choice made before the × did not send anything more.
    expect(answers()).toHaveLength(1);
    const { html } = await draw(async () => {
      const React = await import("react");
      const { Transcript } = await import("../components/Transcript");
      return React.createElement(Transcript, {
        thread: store.getState().threads.t16 as ThreadSnapshot,
        transcript: store.getState().transcripts.t16!,
        change: true,
      });
    });
    const rows = html.match(/<div class="item item-detail item-question[^"]*"[\s\S]*?<\/button>/g) ?? [];
    expect(rows).toHaveLength(1);
    expect(rows[0]).toContain("item-question-closed");
    expect(words(rows[0]!)).toBe("Database Closed without an answer");
  });

  it("the engine's refusal shows in the panel, in its own words, and the answer can be given again", async () => {
    const store = await open();
    const { QUESTION_NOT_OPEN } = await import("./mock");
    await opened(store, "t16");
    pretend().answeredElsewhere("t16");
    store.chooseOption("t16", "SQLite");
    await until(() => draftOf(store)?.refusal != null, "the refusal never came");
    expect(draftOf(store)).toMatchObject({ sending: false, refusal: QUESTION_NOT_OPEN });
    const { html } = await panel(store, "t16");
    expect(panelOf(html)).toContain(`<p class="question-refusal" role="alert">${QUESTION_NOT_OPEN}</p>`);
    expect(sendButton((await actions(store, "t16")).html)).toEqual({ words: "Submit answer", on: true });
    expect(await store.dismissQuestion("t16")).toBe(QUESTION_NOT_OPEN);
  });

  it("Stop closes every open question without an answer", async () => {
    const store = await open();
    await opened(store, "t16");
    store.interrupt("t16");
    await until(() => openId(store) === null, "the questions never closed");
    expect(questionItems(store, "t16").map((item) => item.resolved)).toEqual([
      { answers: [], dismissed: true },
      { answers: [], dismissed: true },
    ]);
  });

  it("a question asked later: the thread waits for an answer, and the alert says so", async () => {
    const store = await open();
    expect(pretend().questionAsks("t15")).toContain("asks: Which database should the app use?");
    await until(() => store.getState().threads.t15!.meta.status === "waiting_approval", "t15 never waited");
    await opened(store, "t15");
    expect(store.asksQuestion(store.getState(), "t15")).toBe(true);
    expect(words(panelOf((await panel(store, "t15")).html))).toContain("Database Which database should the app use?");
  });

  it("a request answered here, then one with the same id (its AI program started again): a fresh panel, not Submitting...", async () => {
    const store = await open();
    pretend().questionAsks("t15", "ask-1");
    await opened(store, "t15");
    store.chooseOption("t15", "SQLite");
    await until(() => openId(store, "t15") === null, "the first ask-1 was never answered");
    expect(store.getState().questionDrafts.t15).toBeUndefined();
    pretend().questionAsks("t15", "ask-1");
    await until(() => openId(store, "t15") === "ask-1", "the second ask-1 was never shown");
    expect(draftOf(store, "t15")).toBeUndefined();
    expect(sendButton((await actions(store, "t15")).html)).toEqual({ words: "Submit answer", on: false });
    store.chooseOption("t15", "MySQL");
    await until(() => openId(store, "t15") === null, "the second ask-1 was never answered");
    expect(answers().map((req) => "answer" in req && req.answer.answers)).toEqual([
      [{ id: "q1", labels: ["SQLite"], text: "" }],
      [{ id: "q1", labels: ["MySQL"], text: "" }],
    ]);
  });
});

describe("in the thread afterwards", () => {
  it("a closed question is one row with the header and the answers; unfolded, each question with its answer", async () => {
    const store = await open();
    await opened(store, "t6");
    const item = questionItems(store, "t6")[0]!;
    expect(item.resolved).not.toBeNull();
    const { html } = await draw(async () => {
      const React = await import("react");
      const { Transcript } = await import("../components/Transcript");
      return React.createElement(Transcript, {
        thread: store.getState().threads.t6 as ThreadSnapshot,
        transcript: store.getState().transcripts.t6!,
        change: true,
      });
    });
    const row = html.match(/<div class="item item-detail item-question[^"]*"[\s\S]*?<\/button>/)?.[0] ?? "";
    expect(row).not.toContain("item-question-closed");
    expect(row).toContain("question-row-said question-row-answered");
    expect(words(row)).toBe("Format Markdown · By date, like 2026-03-14 Team sync");
    const unfolded = await draw(async () => {
      const React = await import("react");
      const { QuestionRow } = await import("../components/Transcript");
      return React.createElement(QuestionRow, { item, startOpen: true });
    });
    expect(words(unfolded.html)).toContain(
      "Which format should the files be in? Markdown How should the files be named? By date, like 2026-03-14 Team sync",
    );
  });
});

describe("the thread's mark in the list", () => {
  it("Input, in its own colour, while a question is open; counted among the threads that need you", async () => {
    const store = await open();
    await opened(store, "t16");
    const { html, text } = await draw();
    const row = html.match(/<div class="[^"]*" data-thread-id="t16"[\s\S]*?(?=<div class="thread-card)/)?.[0] ?? "";
    expect(row).toContain('<div class="thread-card thread-card-selected thread-card-asks" data-thread-id="t16">');
    const card = row.match(/<span class="card-state card-state-input">[\s\S]*?<\/span><\/span>/)?.[0] ?? "";
    expect(words(card)).toBe("Input");
    expect(row).not.toContain("card-state-asks");
    // The thread's icon: T3 Code's message-circle-question.
    expect(card).toContain("M2.992 16.342");
    expect(text).toContain("Plan the room booking app — needs you");
  });
});

describe("the list knows a question is open, from the thread's meta", () => {
  /** The thread's card in the list, as drawn. */
  const cardOf = (html: string, thread: string) =>
    html.match(new RegExp(`<div class="[^"]*" data-thread-id="${thread}"[\\s\\S]*?(?=<div class="thread-card|</div></div></div>)`))?.[0] ?? "";
  const markOf = (html: string, thread: string) => cardOf(html, thread).match(/class="card-state card-state-([a-z]+)"/)?.[1] ?? null;
  const metaOf = (store: Store) => store.getState().threads.t16!.meta;
  const answer = async (question_id: string, answers: unknown[], dismissed = false) => {
    const api = await (await import("./bridge")).backend();
    await api.request({ answer: { thread: "t16", question_id, answers, dismissed } } as Request);
  };

  it("a thread never opened in this window shows Input", async () => {
    const store = await open();
    expect(store.getState().loaded.t16).toBeUndefined();
    expect(store.getState().transcripts.t16).toBeUndefined();
    expect(metaOf(store).asks_question).toBe(true);
    const { html } = await draw();
    expect(markOf(html, "t16")).toBe("input");
    expect(words(cardOf(html, "t16"))).toContain("Input");
    // Still not opened: the mark came from the list alone.
    expect(store.getState().loaded.t16).toBeUndefined();
  });

  it("the mark goes when the questions are answered (and the AI goes on)", async () => {
    const store = await open();
    await answer("q-database", [{ id: "q1", labels: ["SQLite"], text: "" }]);
    expect(metaOf(store).asks_question).toBe(true);
    expect(markOf((await draw()).html, "t16")).toBe("input");
    await answer("q-first-version", [
      { id: "q1", labels: ["Calendar view"], text: "" },
      { id: "q2", labels: [], text: "Room booker" },
      { id: "q3", labels: ["Company accounts"], text: "" },
    ]);
    await until(() => metaOf(store).asks_question === undefined, "the meta never said the questions were answered");
    await until(() => metaOf(store).status === "running", "the AI never went on");
    expect(markOf((await draw()).html, "t16")).toBe("running");
  });

  it("the mark goes when the questions are dismissed", async () => {
    const store = await open();
    await answer("q-database", [], true);
    await answer("q-first-version", [], true);
    await until(() => metaOf(store).asks_question === undefined, "the meta never said the questions were dismissed");
    expect(markOf((await draw()).html, "t16")).not.toBe("input");
  });

  it("the mark goes when the turn is stopped: the engine closes the open questions itself", async () => {
    const store = await open();
    store.interrupt("t16");
    await until(() => metaOf(store).asks_question === undefined && metaOf(store).status === "idle", "the stop never arrived");
    expect(["input", "asks"]).not.toContain(markOf((await draw()).html, "t16"));
    // Opened afterwards: both closed by the engine's own question_resolved (the page's
    // safety net at a turn's end would have left them without one).
    await opened(store, "t16");
    expect(questionItems(store, "t16").map((item) => item.resolved)).toEqual([
      { answers: [], dismissed: true },
      { answers: [], dismissed: true },
    ]);
  });

  it("the meta and the history: either one saying a question is open is enough", async () => {
    const store = await open();
    await opened(store, "t6");
    // The meta says so, the history (loaded) has none open yet: the notice came first.
    expect(store.asksQuestion(store.getState(), "t6", { asks_question: true })).toBe(true);
    expect(store.asksQuestion(store.getState(), "t6", {})).toBe(false);
    // The history has one open, the meta says nothing (an engine from before, or the notice not here yet).
    await opened(store, "t16");
    expect(store.asksQuestion(store.getState(), "t16", {})).toBe(true);
  });

  it("the mark goes when the thread's AI program goes", async () => {
    const store = await open();
    await opened(store, "t16");
    expect(pretend().programGoes("t16")).toBe("The AI program of “Plan the room booking app” went.");
    await until(() => openId(store) === null, "the questions never closed");
    await until(() => metaOf(store).asks_question === undefined && metaOf(store).status === "error", "the failure never arrived");
    expect(questionItems(store, "t16").map((item) => item.resolved?.dismissed)).toEqual([true, true]);
    expect(markOf((await draw()).html, "t16")).toBe("failed");
  });

  it("a question asked later in a thread never opened: Input at once", async () => {
    const store = await open();
    pretend().questionAsks("t15");
    await until(() => store.getState().threads.t15!.meta.asks_question === true, "the meta never said a question was open");
    expect(store.getState().loaded.t15).toBeUndefined();
    expect(markOf((await draw()).html, "t15")).toBe("input");
  });

  it("an engine from before the field: Approval until the thread is opened, then Input", async () => {
    const store = await open(null, () => pretend().questionMarks(false));
    expect(metaOf(store).asks_question).toBeUndefined();
    expect(markOf((await draw()).html, "t16")).toBe("asks");
    await opened(store, "t16");
    expect(markOf((await draw()).html, "t16")).toBe("input");
  });
});

describe("a device that may only look", () => {
  it("on the phone: the question and its options are shown, nothing can be chosen, no ×, and the approval cards' sentence; an answer is refused", async () => {
    const page = await openPhone("?phone");
    const store = page.store as Store;
    phoneSwitches().rights("look");
    await until(() => store.getState().connect?.rights === "look", "the rights never came");
    await opened(store, "t16");
    expect(openId(store)).toBe("q-database");
    const { html, text } = await draw();
    expect(text).toContain(ANSWER_ELSEWHERE);
    const drawer = panelOf(html);
    expect(words(drawer)).toContain("Database Which database should the app use? SQLite One file, nothing to run.");
    expect(drawer).not.toContain(DISMISS);
    expect(drawer.match(/class="question-option "[^>]*disabled=""/g)).toHaveLength(3);
    // A phone shows no number keys (T3 Code's phone app has none either).
    expect(drawer).not.toContain("<kbd>");
    expect(html).not.toContain("answer-send");
    // Asked anyway, the engine says no.
    store.chooseOption("t16", "SQLite");
    await until(() => draftOf(store)?.refusal != null, "the refusal never came");
    expect(draftOf(store)?.refusal).toBe("This device may only look at PC. Nothing can be changed there from here.");
    expect(page.asked.filter(({ req }) => typeof req === "object" && "answer" in req)).toHaveLength(1);
  });

  it("on the phone that may do everything: the panel with its × and options, without number keys", async () => {
    const page = await openPhone("?phone");
    const store = page.store as Store;
    await opened(store, "t16");
    const { html } = await draw();
    const drawer = panelOf(html);
    expect(drawer).toContain(DISMISS);
    expect(drawer).not.toContain("<kbd>");
    expect(sendButton(html)).toEqual({ words: "Submit answer", on: false });
  });
});

describe("an engine from before the questions", () => {
  it("lists no asking thread, sends no question events, and refuses an answer; nothing breaks", async () => {
    const store = await open("questions");
    expect(store.getState().threads.t16).toBeUndefined();
    await opened(store, "t6");
    expect(questionItems(store, "t6")).toEqual([]);
    expect(store.getState().transcripts.t6!.asking).toEqual([]);
    expect(store.asksQuestion(store.getState(), "t6")).toBe(false);
    const { html } = await draw();
    expect(html).not.toContain("question-panel");
    expect(html).not.toContain("card-state-input");
    const api = await (await import("./bridge")).backend();
    await expect(api.request({ answer: { thread: "t6", question_id: "q-notes-format", answers: [], dismissed: true } })).rejects.toThrow(
      "unknown variant `answer`",
    );
  });

  it("?old: the same, from the start", async () => {
    vi.stubGlobal("location", { search: "?old" });
    const store = await open();
    expect(store.getState().threads.t16).toBeUndefined();
    await opened(store, "t6");
    expect(questionItems(store, "t6")).toEqual([]);
    expect(pretend().questionAsks("t15")).toBe("This engine is from before the AI's questions with choices.");
  });
});
