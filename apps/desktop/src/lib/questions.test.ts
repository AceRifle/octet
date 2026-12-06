// The AI's questions with choices, without a screen: reading the events (and
// leaving out what the contract does not name), the answer rules (a single
// choice, several, typing un-choosing, a question without options, one that
// takes only its options), where the panel stands and what its button says,
// the number keys, the exact requests, the row of a closed question, the
// thread's mark in the list, and the transcript's open questions.

import { describe, expect, it } from "vitest";

import { rowMark } from "./carryon";
import {
  allAnswers,
  answerOf,
  answerRequest,
  answersOf,
  answerWords,
  buttonWords,
  canPress,
  CHOOSE_ABOVE,
  CLOSED_UNANSWERED,
  countWords,
  dismissRequest,
  firstLineOf,
  freshDraft,
  INPUT_MARK,
  isAskTool,
  isChosen,
  keyOf,
  NEXT_QUESTION,
  optionForKey,
  placeholderFor,
  progressOf,
  questionsOf,
  resolvedRow,
  settledDrafts,
  SUBMIT_ANSWER,
  SUBMIT_ANSWERS,
  SUBMITTING,
  toggled,
  TYPE_ANSWER,
  TYPE_OR_CHOOSE,
  typed,
  type Draft,
  type QuestionDraft,
} from "./questions";
import { cardState } from "./threadlist";
import { applyEvents, EMPTY, openQuestion } from "./transcript";
import type { AskedQuestion, EventKind, OctetEvent } from "./types";

const ONE: AskedQuestion = {
  id: "q1",
  header: "Database",
  question: "Which database should the app use?",
  options: [{ label: "SQLite", description: "One file." }, { label: "Postgres" }, { label: "MySQL" }],
  multiple: false,
  other: true,
};
const SEVERAL: AskedQuestion = {
  id: "q2",
  header: "Features",
  question: "Which features?",
  options: [{ label: "Calendar view" }, { label: "Email reminders" }, { label: "Recurring bookings" }],
  multiple: true,
  other: true,
};
const TYPED: AskedQuestion = { id: "q3", header: "Name", question: "What should it be called?", options: [], multiple: false, other: true };
const ONLY_OPTIONS: AskedQuestion = {
  id: "q4",
  header: "Sign-in",
  question: "How do people sign in?",
  options: [{ label: "Company accounts" }, { label: "Email and password" }],
  multiple: false,
  other: false,
};

const draftOf = (request: string, answers: Record<string, Draft>, index = 0): QuestionDraft => ({ ...freshDraft(request), answers, index });

describe("reading a question_request", () => {
  it("keeps only the fields the contract names, and leaves a field from a newer engine out", () => {
    const read = questionsOf([
      {
        id: "q1",
        header: "Database",
        question: "Which?",
        options: [{ label: "SQLite", description: "One file.", preview: "`app.db`", colour: "blue" }, { label: "Postgres", icon: "elephant" }],
        multiple: false,
        other: true,
        timeout: 30,
      },
    ]);
    expect(read).toEqual([
      {
        id: "q1",
        header: "Database",
        question: "Which?",
        options: [{ label: "SQLite", description: "One file.", preview: "`app.db`" }, { label: "Postgres" }],
        multiple: false,
        other: true,
      },
    ]);
  });

  it("gives a missing header as nothing, takes typing for a question without options, and several only where there are options", () => {
    expect(questionsOf([{ id: "q1", question: "Name?", options: [], multiple: true, other: false }])).toEqual([
      { id: "q1", header: "", question: "Name?", options: [], multiple: false, other: true },
    ]);
    // `other` is true unless it is false.
    expect(questionsOf([{ id: "q1", question: "Which?", options: [{ label: "A" }] }])[0]).toMatchObject({ other: true, multiple: false });
    expect(questionsOf([{ id: "q1", question: "Which?", options: [{ label: "A" }], other: false }])[0]).toMatchObject({ other: false });
  });

  it("leaves out a question without an id or a text, an option without a label, and anything that is not a list", () => {
    expect(questionsOf("no")).toEqual([]);
    expect(questionsOf([null, 3, { question: "No id?" }, { id: "q2", question: "  " }])).toEqual([]);
    expect(questionsOf([{ id: "q1", question: "Which?", options: [{ label: "" }, { description: "no label" }, "A", { label: "B" }] }])[0]!.options).toEqual([
      { label: "B" },
    ]);
  });

  it("reads the answers of a question_resolved", () => {
    expect(answersOf([{ id: "q1", labels: ["SQLite", 3], text: "", extra: true }, { labels: [] }, "x"])).toEqual([
      { id: "q1", labels: ["SQLite"], text: "" },
    ]);
    expect(answersOf(undefined)).toEqual([]);
  });
});

describe("the answer rules", () => {
  it("a single choice: choosing replaces what was chosen and clears what was typed", () => {
    const first = toggled(ONE, undefined, "SQLite");
    expect(first).toEqual({ labels: ["SQLite"], text: "" });
    expect(toggled(ONE, { labels: ["SQLite"], text: "" }, "Postgres")).toEqual({ labels: ["Postgres"], text: "" });
    // Choosing the same again keeps it chosen (a radio).
    expect(toggled(ONE, first, "SQLite")).toEqual({ labels: ["SQLite"], text: "" });
    expect(answerOf(ONE, first)).toEqual({ id: "q1", labels: ["SQLite"], text: "" });
  });

  it("a single choice: typing un-chooses the option, and the typed text is the answer", () => {
    const chosen = toggled(ONE, undefined, "SQLite");
    const typing = typed(ONE, chosen, "DuckDB");
    expect(typing).toEqual({ labels: [], text: "DuckDB" });
    expect(isChosen(ONE, typing, "SQLite")).toBe(false);
    expect(answerOf(ONE, typing)).toEqual({ id: "q1", labels: [], text: "DuckDB" });
    // Spaces alone un-choose nothing.
    expect(typed(ONE, chosen, "   ")).toEqual({ labels: ["SQLite"], text: "   " });
    expect(answerOf(ONE, typed(ONE, chosen, "   "))).toEqual({ id: "q1", labels: ["SQLite"], text: "" });
  });

  it("several: options toggle, in the options' order, and typed text stands beside them", () => {
    let draft = toggled(SEVERAL, undefined, "Recurring bookings");
    draft = toggled(SEVERAL, draft, "Calendar view");
    expect(isChosen(SEVERAL, draft, "Calendar view")).toBe(true);
    draft = typed(SEVERAL, draft, "  Room photos ");
    expect(draft.labels).toEqual(["Recurring bookings", "Calendar view"]);
    expect(answerOf(SEVERAL, draft)).toEqual({ id: "q2", labels: ["Calendar view", "Recurring bookings"], text: "Room photos" });
    draft = toggled(SEVERAL, draft, "Calendar view");
    expect(answerOf(SEVERAL, draft)).toEqual({ id: "q2", labels: ["Recurring bookings"], text: "Room photos" });
    // Nothing chosen and nothing typed is no answer (the engine refuses an empty one).
    expect(answerOf(SEVERAL, toggled(SEVERAL, toggled(SEVERAL, undefined, "Calendar view"), "Calendar view"))).toBeNull();
  });

  it("a question without options takes a typed answer only", () => {
    expect(answerOf(TYPED, undefined)).toBeNull();
    expect(answerOf(TYPED, typed(TYPED, undefined, "Room booker"))).toEqual({ id: "q3", labels: [], text: "Room booker" });
    expect(toggled(TYPED, undefined, "Anything")).toEqual({ labels: [], text: "" });
  });

  it("a question that takes only its options ignores typing, and an option it does not have changes nothing", () => {
    const chosen = toggled(ONLY_OPTIONS, undefined, "Company accounts");
    expect(typed(ONLY_OPTIONS, chosen, "Magic links")).toBe(chosen);
    expect(answerOf(ONLY_OPTIONS, { labels: ["Company accounts"], text: "left over" })).toEqual({ id: "q4", labels: ["Company accounts"], text: "" });
    expect(toggled(ONLY_OPTIONS, chosen, "Magic links")).toBe(chosen);
    expect(answerOf(ONLY_OPTIONS, { labels: ["Magic links"], text: "" })).toBeNull();
  });

  it("every answer, in the questions' order, or nothing while one has none", () => {
    const answers = { q1: toggled(ONE, undefined, "Postgres"), q3: typed(TYPED, undefined, "Room booker") };
    expect(allAnswers([ONE, TYPED], answers)).toEqual([
      { id: "q1", labels: ["Postgres"], text: "" },
      { id: "q3", labels: [], text: "Room booker" },
    ]);
    expect(allAnswers([ONE, TYPED, SEVERAL], answers)).toBeNull();
  });
});

describe("where the panel stands", () => {
  it("one question: Submit answer, pressed once it has an answer; no count", () => {
    const empty = progressOf([ONE], undefined)!;
    expect(empty).toMatchObject({ index: 0, count: 1, isLast: true, canAdvance: false, complete: false });
    expect(buttonWords(empty, false)).toBe(SUBMIT_ANSWER);
    expect(canPress(empty, false)).toBe(false);
    expect(countWords(empty)).toBeNull();
    const answered = progressOf([ONE], draftOf("r", { q1: { labels: ["SQLite"], text: "" } }))!;
    expect(canPress(answered, false)).toBe(true);
    expect(buttonWords(answered, true)).toBe(SUBMITTING);
    expect(canPress(answered, true)).toBe(false);
  });

  it("several questions: the count, Next question once this one has an answer, then Submit answers once all have", () => {
    const questions = [SEVERAL, TYPED, ONLY_OPTIONS];
    const first = progressOf(questions, draftOf("r", {}))!;
    expect(countWords(first)).toBe("1/3");
    expect(buttonWords(first, false)).toBe(NEXT_QUESTION);
    expect(canPress(first, false)).toBe(false);
    const chosen = progressOf(questions, draftOf("r", { q2: { labels: ["Calendar view"], text: "" } }))!;
    expect(canPress(chosen, false)).toBe(true);
    const last = progressOf(questions, draftOf("r", { q2: { labels: ["Calendar view"], text: "" }, q4: { labels: ["Company accounts"], text: "" } }, 2))!;
    expect(countWords(last)).toBe("3/3");
    expect(buttonWords(last, false)).toBe(SUBMIT_ANSWERS);
    // The last one has an answer, the second not yet: not complete.
    expect(last).toMatchObject({ isLast: true, canAdvance: true, complete: false });
    expect(canPress(last, false)).toBe(false);
    // An index past the end is kept inside the list.
    expect(progressOf(questions, draftOf("r", {}, 9))!.index).toBe(2);
    expect(progressOf([], undefined)).toBeNull();
  });

  it("the message box's placeholder: options only, typing only, options and typing", () => {
    expect(placeholderFor(ONLY_OPTIONS)).toBe(CHOOSE_ABOVE);
    expect(placeholderFor(TYPED)).toBe(TYPE_ANSWER);
    expect(placeholderFor(ONE)).toBe(TYPE_OR_CHOOSE);
    expect([CHOOSE_ABOVE, TYPE_ANSWER, TYPE_OR_CHOOSE]).toEqual([
      "Choose an option above",
      "Type your answer",
      "Type your own answer, or leave this blank to use the selected option",
    ]);
  });
});

describe("the number keys", () => {
  it("1 to 9 choose the option of that number; the rest are left alone", () => {
    expect(keyOf(0)).toBe("1");
    expect(keyOf(8)).toBe("9");
    expect(keyOf(9)).toBeNull();
    expect(optionForKey({ key: "2" }, ONE)).toBe(1);
    expect(optionForKey({ key: "4" }, ONE)).toBeNull();
    expect(optionForKey({ key: "0" }, ONE)).toBeNull();
    expect(optionForKey({ key: "a" }, ONE)).toBeNull();
    expect(optionForKey({ key: "1" }, TYPED)).toBeNull();
  });

  it("not with a modifier, held down, already taken, in a field or in a menu or dialog", () => {
    for (const press of [
      { key: "1", ctrlKey: true },
      { key: "1", metaKey: true },
      { key: "1", altKey: true },
      { key: "1", repeat: true },
      { key: "1", defaultPrevented: true },
      { key: "1", inField: true },
      { key: "1", inPopup: true },
    ]) {
      expect(optionForKey(press, ONE)).toBeNull();
    }
  });
});

describe("the requests", () => {
  it("the answers, and the ×, exactly as the contract shapes them", () => {
    expect(answerRequest("t16", "q-database", [{ id: "q1", labels: ["SQLite"], text: "" }])).toEqual({
      answer: { thread: "t16", question_id: "q-database", answers: [{ id: "q1", labels: ["SQLite"], text: "" }], dismissed: false },
    });
    expect(dismissRequest("t16", "q-database")).toEqual({ answer: { thread: "t16", question_id: "q-database", answers: [], dismissed: true } });
  });
});

describe("the row of a closed question", () => {
  it("chosen, several and typed answers: the header, and the answers in one line", () => {
    const row = resolvedRow([ONE, SEVERAL, TYPED], {
      answers: [
        { id: "q1", labels: ["SQLite"], text: "" },
        { id: "q2", labels: ["Calendar view", "Email reminders"], text: "Room photos" },
        { id: "q3", labels: [], text: "Room booker" },
      ],
      dismissed: false,
    });
    expect(row).toEqual({
      head: "Database",
      said: "SQLite · Calendar view, Email reminders, Room photos · Room booker",
      answered: true,
      each: [
        { id: "q1", question: ONE.question, answer: "SQLite" },
        { id: "q2", question: SEVERAL.question, answer: "Calendar view, Email reminders, Room photos" },
        { id: "q3", question: TYPED.question, answer: "Room booker" },
      ],
    });
  });

  it("without a header: the question's first line, plain", () => {
    const plain = { ...ONE, header: " ", question: "\n## Which **database** should `the app` use?\n\nMore words." };
    expect(resolvedRow([plain], { answers: [{ id: "q1", labels: ["MySQL"], text: "" }], dismissed: false }).head).toBe(
      "Which database should the app use?",
    );
    expect(firstLineOf("- a list item")).toBe("a list item");
    expect(resolvedRow([], null).head).toBe("Answered questions");
  });

  it("dismissed, or closed without an answer: says so", () => {
    expect(resolvedRow([ONE], { answers: [], dismissed: true })).toMatchObject({ head: "Database", said: CLOSED_UNANSWERED, answered: false });
    expect(resolvedRow([ONE], null)).toMatchObject({ said: "Closed without an answer", answered: false, each: [{ id: "q1", answer: "" }] });
    expect(answerWords({ labels: [], text: "  " })).toBe("");
  });
});

describe("the thread's mark in the list", () => {
  it("Input while a question is open, Approval for an OK", () => {
    expect(rowMark({ status: "waiting_approval" }, null, false, true)).toBe("input");
    expect(rowMark({ status: "waiting_approval" }, null, false)).toBe("asks");
    expect(rowMark({ status: "running" }, null, false, true)).toBe("running");
    expect(cardState("input", null)).toEqual({ mark: "input", words: INPUT_MARK });
    expect(INPUT_MARK).toBe("Input");
    expect(cardState("asks", null)).toEqual({ mark: "asks", words: "Approval" });
  });
});

describe("the transcript's open questions", () => {
  const at = (kinds: EventKind[]): OctetEvent[] => kinds.map((kind, index) => ({ ts: new Date(2026, 0, 1, 12, 0, index).toISOString(), kind }));
  const request = (id: string, questions: unknown): EventKind => ({ type: "question_request", id, questions }) as unknown as EventKind;

  it("the oldest open request is shown; answered, the next; the item stays in its place with its answers", () => {
    const transcript = applyEvents(
      EMPTY,
      at([
        { type: "user_message", text: "Start." },
        request("r1", [ONE]),
        request("r2", [TYPED]),
        request("r1", [ONE]),
      ]),
    );
    expect(transcript.asking.map((open) => open.id)).toEqual(["r1", "r2"]);
    expect(openQuestion(transcript)?.id).toBe("r1");
    expect(transcript.items.filter((item) => item.type === "question")).toHaveLength(2);
    const answered = applyEvents(transcript, at([{ type: "question_resolved", id: "r1", answers: [{ id: "q1", labels: ["SQLite"], text: "" }], dismissed: false }]));
    expect(openQuestion(answered)?.id).toBe("r2");
    expect(answered.items.find((item) => item.type === "question" && item.id === "r1")).toMatchObject({
      resolved: { answers: [{ id: "q1", labels: ["SQLite"], text: "" }], dismissed: false },
    });
    const dismissed = applyEvents(answered, at([{ type: "question_resolved", id: "r2", answers: [{ id: "q3", labels: [], text: "ignored" }], dismissed: true }]));
    expect(openQuestion(dismissed)).toBeNull();
    expect(dismissed.items.find((item) => item.type === "question" && item.id === "r2")).toMatchObject({ resolved: { answers: [], dismissed: true } });
  });

  it("a turn that ends closes what is still open; a request without questions is not drawn", () => {
    const ended = applyEvents(EMPTY, at([request("r1", [ONE]), { type: "turn_completed", stop: "completed" }]));
    expect(openQuestion(ended)).toBeNull();
    expect(ended.items.find((item) => item.type === "question")).toMatchObject({ resolved: null });
    const empty = applyEvents(EMPTY, at([request("r9", []), request("", [ONE])]));
    expect(empty.asking).toEqual([]);
    expect(empty.items.filter((item) => item.type === "question")).toEqual([]);
  });

  it("the answers being made go when their request is resolved, and only then", () => {
    const drafts = { t1: { ...freshDraft("ask-1"), sending: true }, t2: freshDraft("ask-1") };
    const resolved = (id: string): EventKind => ({ type: "question_resolved", id, answers: [], dismissed: false });
    expect(settledDrafts(drafts, "t1", at([resolved("ask-2"), request("ask-1", [ONE])]))).toBe(drafts);
    expect(settledDrafts(drafts, "t3", at([resolved("ask-1")]))).toBe(drafts);
    expect(settledDrafts(drafts, "t1", at([resolved("ask-1"), request("ask-1", [ONE])]))).toEqual({ t2: freshDraft("ask-1") });
  });

  it("Octet's own ask tool, by every naming, is the question's row only, not a tool row beside it", () => {
    for (const name of ["mcp__octet__ask", "ask (octet MCP Server)", "Run mcp_octet_ask", "Run mcp_octet_ask?", "octet.ask", "octet/ask"]) {
      expect(isAskTool(name), name).toBe(true);
    }
    for (const name of ["ask", "mcp__other__ask", "mcp__octet__asks", "mcp__octet__secret_run", "Run mcp_octet_asks", "AskUserQuestion"]) {
      expect(isAskTool(name), name).toBe(false);
    }
    const transcript = applyEvents(
      EMPTY,
      at([
        { type: "tool_call", id: "t1", name: "mcp__octet__ask", input: { questions: [{ question: "Which database?" }] } },
        request("r1", [ONE]),
        { type: "question_resolved", id: "r1", answers: [{ id: "q1", labels: ["SQLite"], text: "" }], dismissed: false },
        { type: "tool_result", id: "t1", output: '{"answers":[]}', is_error: false },
        { type: "tool_call", id: "t2", name: "mcp__other__ask", input: {} },
      ]),
    );
    expect(transcript.items.map((item) => item.type)).toEqual(["question", "tool"]);
    expect(transcript.items.find((item) => item.type === "tool")).toMatchObject({ id: "t2" });
  });
});
