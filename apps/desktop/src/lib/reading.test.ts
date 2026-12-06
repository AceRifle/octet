// Reading a computer that is off or closed, from what Connect kept of its
// conversations, and continuing such a conversation on another computer.
// Each case is a page of its own, against a stand-in of its own.

import { describe, expect, it } from "vitest";

import { carriedOf, destinations, EARLIEST_LEFT_OUT } from "./adopt";
import { awayInThread, copyLine, offeredFor, readsCopy, shownAsRead } from "./machines";
import { kindOf, openWithOthers, switches, tick, until } from "./others.fixture";
import type { Item } from "./transcript";
import type { Request } from "./types";
import { ADOPT_MESSAGES } from "./types";

const numbersOf = (items: readonly Item[]) => items.flatMap((item) => (item.seq === null ? [] : [item.seq]));

describe("a computer that goes off while its thread is open", () => {
  it("shows the top line and sends nothing; back on, the line goes and nothing is there twice", async () => {
    const { store, mock, said } = await openWithOthers(() => switches().laptop("on"));
    const laptop = () => store.getState().machines[mock.MOCK_LAPTOP]!;
    expect(laptop().reading).toBe("machine");
    store.selectThread("l1");
    await until(() => store.getState().loaded.l1 === true, "l1 was never loaded");
    const before = said("l1");
    expect(before).toContain("user: Where should the tomatoes go? Here is the plan of the garden.");
    expect(copyLine(laptop())).toBeNull();

    switches().laptop("off");
    await until(() => readsCopy(laptop()), "the page never switched to Connect's copy");
    await tick(100);
    expect(copyLine(laptop())).toBe(
      "Laptop is off. You can read this conversation; to continue it, switch Laptop on — or continue it on another computer.",
    );
    // Nothing that changes the thread is offered, and nothing is sent.
    expect(offeredFor(laptop(), store.getState().connect!.rights)).toEqual({ here: false, change: false, send: false });
    expect(await store.send("Water them tomorrow")).toBe(false);
    expect(store.getState().toasts.at(-1)?.text).toBe("Laptop is off. To send a message here, it has to be on.");
    // The conversation stays as it was.
    expect(said("l1")).toEqual(before);
    expect(store.getState().selected).toBe("l1");

    switches().laptop("on");
    await until(() => laptop().reading === "machine", "Laptop itself never answered again");
    await tick(200);
    expect(copyLine(laptop())).toBeNull();
    expect(offeredFor(laptop(), store.getState().connect!.rights)).toEqual({ here: false, change: true, send: true });
    // Carried on from the last number held: every event once.
    expect(said("l1")).toEqual(before);
    const numbers = numbersOf(store.getState().transcripts.l1!.items);
    expect(new Set(numbers).size).toBe(numbers.length);
    // It is the machine's own thread again: a message goes to Laptop.
    expect(await store.send("Water them tomorrow")).toBe(true);
  });
});

describe("a computer that is off or closed", () => {
  it("lists the threads of one that is off, and opens one to read", async () => {
    const { store, mock, said } = await openWithOthers();
    const laptop = store.getState().machines[mock.MOCK_LAPTOP]!;
    expect(readsCopy(laptop)).toBe(true);
    expect(store.getState().threads.l1).toBeDefined();
    expect(store.getState().threads.l2).toBeDefined();
    store.selectThread("l1");
    await until(() => store.getState().loaded.l1 === true, "l1 was never loaded from the copy");
    expect(said("l1")).toEqual([
      "user: Where should the tomatoes go? Here is the plan of the garden.",
      "assistant: Along the south fence: they get the most sun there, and the beans can climb the trellis next to them.",
    ]);
    // Its pictures are there, not in the copy.
    expect(await store.loadImage("l1", "C:\\Users\\sam\\Pictures\\garden-plan.png")).toBeNull();
    expect(awayInThread(laptop)).toBe("Laptop is off. To send a message here, it has to be on.");
    // Files cannot be attached there meanwhile.
    expect(store.takesFilesIn(store.getState(), "l1")).toBe(false);
  });

  it("shows a thread that was working on a computer that is off as not working", () => {
    const working = { meta: { status: "running" } } as Parameters<typeof shownAsRead>[0];
    const off = { name: "Laptop", reach: "down", online: false, why: null, reading: "copy", closed: false } as const;
    const closed = { ...off, online: true, closed: true } as const;
    expect(shownAsRead(working, off).meta.status).toBe("idle");
    // One that is closed really works on.
    expect(shownAsRead(working, closed).meta.status).toBe("running");
    expect(shownAsRead(working, { ...off, reading: "machine" }).meta.status).toBe("running");
  });

  it("lets the conversation of a closed computer grow as the thread works there", async () => {
    const { store, mock, said } = await openWithOthers();
    const workshop = () => store.getState().machines[mock.MOCK_WORKSHOP]!;
    expect(readsCopy(workshop())).toBe(true);
    expect(copyLine(workshop())).toBe("Workshop is closed to other devices right now. You can read this conversation.");
    store.selectThread("w1");
    await until(() => store.getState().loaded.w1 === true, "w1 was never loaded from the copy");
    const before = said("w1");
    switches().workshopWorks("The test cut at 900 mm/min was clean.");
    await until(() => said("w1").length > before.length, "what Workshop said never arrived");
    expect(said("w1")).toEqual([...before, "assistant: The test cut at 900 mm/min was clean."]);
    expect(await store.send("Thanks")).toBe(false);
    expect(store.getState().toasts.at(-1)?.text).toBe(
      "Workshop is closed to other devices right now, so no message can be sent to it from here.",
    );
  });
});

describe("Continue on…", () => {
  it("offers this computer and the computers that are on, never the thread's own", async () => {
    const { store, mock } = await openWithOthers();
    const state = store.getState();
    const able = () => true;
    expect(destinations(state.connect, state.machines, mock.MOCK_LAPTOP, able).map((entry) => entry.name)).toEqual([
      "This PC",
      "Server",
    ]);
    // A thread of this computer goes only elsewhere.
    expect(destinations(state.connect, state.machines, null, able).map((entry) => entry.machine)).toEqual([mock.MOCK_SERVER]);
  });

  it("sends the messages in order without the steps, the title and where it came from, and opens the new thread", async () => {
    const { store, mock, asked, said } = await openWithOthers();
    store.selectThread("l1");
    await until(() => store.getState().loaded.l1 === true, "l1 was never loaded");
    asked.length = 0;
    expect(await store.continueOn("l1", mock.MOCK_SERVER, "/home/sam/projects/garden")).toBeNull();
    const sent = asked.filter((entry) => kindOf(entry.req) === "thread_adopt");
    expect(sent.map((entry) => entry.machine)).toEqual([mock.MOCK_SERVER]);
    const adopt = (sent[0]!.req as Extract<Request, { thread_adopt: unknown }>).thread_adopt;
    expect(adopt).toMatchObject({ project_dir: "/home/sam/projects/garden", title: "Plan the vegetable garden", from: "Laptop" });
    expect(adopt.messages).toEqual([
      { role: "user", text: "Where should the tomatoes go? Here is the plan of the garden." },
      {
        role: "assistant",
        text: "Along the south fence: they get the most sun there, and the beans can climb the trellis next to them.",
      },
    ]);
    // The new thread is open, on Server, in that folder.
    const made = store.getState().selected!;
    expect(made).not.toBe("l1");
    expect(store.getState().home[made]).toBe(mock.MOCK_SERVER);
    expect(store.getState().threads[made]?.meta.project_dir).toBe("/home/sam/projects/garden");
    await until(() => store.getState().loaded[made] === true, "the new thread was never followed");
    await until(() => said(made).length === 2, "the carried conversation never showed");
    expect(said(made)[0]).toBe("user: Where should the tomatoes go? Here is the plan of the garden.");
  });

  it("continues on this computer too, and leaves the steps behind", async () => {
    const { store, asked } = await openWithOthers();
    store.selectThread("w1");
    await until(() => store.getState().loaded.w1 === true, "w1 was never loaded");
    asked.length = 0;
    expect(await store.continueOn("w1", null, "C:\\Users\\sam\\cnc")).toBeNull();
    const sent = asked.filter((entry) => kindOf(entry.req) === "thread_adopt");
    expect(sent.map((entry) => entry.machine)).toEqual([null]);
    const adopt = (sent[0]!.req as Extract<Request, { thread_adopt: unknown }>).thread_adopt;
    expect(adopt.from).toBe("Workshop");
    expect(adopt.messages.every((message) => message.role === "user" || message.role === "assistant")).toBe(true);
    expect(store.getState().home[store.getState().selected!]).toBeUndefined();
  });

  it("leaves out the earliest part of a very long conversation, and says so first", () => {
    const items: Item[] = [
      { type: "user", text: "first", seq: 1 } as Item,
      { type: "tool", seq: 2 } as unknown as Item,
      ...Array.from({ length: ADOPT_MESSAGES + 1 }, (_, at) => ({ type: at % 2 ? "assistant" : "user", text: `m${at}`, seq: at + 3 }) as Item),
    ];
    const carried = carriedOf(items);
    expect(carried.cut).toBe(true);
    expect(carried.messages).toHaveLength(ADOPT_MESSAGES);
    expect(carried.messages.at(-1)!.text).toBe(`m${ADOPT_MESSAGES}`);
    expect(carried.messages.some((message) => message.text === "first")).toBe(false);
    // Too much text, with few messages: the newest that fit go.
    const big = carriedOf(items.slice(0, 1).concat(items.slice(2, 6)), { messages: 100, bytes: 6 });
    expect(big).toEqual({
      messages: [
        { role: "assistant", text: "m1" },
        { role: "user", text: "m2" },
        { role: "assistant", text: "m3" },
      ],
      cut: true,
    });
    // A short one goes whole, steps left out.
    expect(carriedOf(items.slice(0, 4))).toEqual({
      messages: [
        { role: "user", text: "first" },
        { role: "user", text: "m0" },
        { role: "assistant", text: "m1" },
      ],
      cut: false,
    });
    expect(EARLIEST_LEFT_OUT).toBe("The earliest part will be left out because this conversation is very long.");
  });
});
