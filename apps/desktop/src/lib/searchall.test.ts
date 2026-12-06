// Searching every computer: this one, each other one that is on, and what
// Connect kept of each that is off or closed. Against the stand-in.

import { describe, expect, it } from "vitest";

import { ALL, HERE, mergeHits, notSearched, type Found, type FoundHit } from "./machines";
import { kindOf, openWithOthers, switches, tick } from "./others.fixture";

const hit = (machine: string | null, thread: string, ts: string): FoundHit => ({
  machine,
  thread,
  title: thread,
  project_dir: "/p",
  seq: 1,
  snippet: "",
  ts,
});

describe("searching everywhere", () => {
  it("merges what the computers found, newest first, each with its computer", async () => {
    const { store, mock } = await openWithOthers();
    const heard: Found[] = [];
    const found = await store.searchEverywhere("the", false, (now) => heard.push(now));
    expect(found.failed).toEqual([]);
    expect(found.waiting).toBe(0);
    const machines = new Set(found.hits.map((entry) => entry.machine));
    expect(machines).toEqual(new Set([null, mock.MOCK_SERVER, mock.MOCK_LAPTOP, mock.MOCK_WORKSHOP]));
    const times = found.hits.map((entry) => Date.parse(entry.ts));
    expect(times).toEqual([...times].sort((a, b) => b - a));
    // Each hit is where its thread is.
    for (const entry of found.hits) expect(store.getState().home[entry.thread] ?? null).toBe(entry.machine);
    // What was found showed as each computer answered.
    expect(heard[0]!.waiting).toBe(4);
    expect(heard.at(-1)!.waiting).toBe(0);
  });

  it("does not wait for a slow computer, and names one that could not be searched", async () => {
    const { store, mock } = await openWithOthers((backend, stand) => {
      const request = backend.request.bind(backend);
      backend.request = async (req, machine) => {
        if (kindOf(req) === "search" && machine === stand.MOCK_SERVER) throw new Error("Server stopped answering.");
        if (kindOf(req) === "search" && machine === stand.MOCK_WORKSHOP) await tick(600);
        return request(req, machine);
      };
    });
    const heard: Found[] = [];
    const searching = store.searchEverywhere("the", false, (now) => heard.push({ ...now }));
    await tick(300);
    // Laptop and this computer have answered; Workshop is still on its way.
    const meanwhile = heard.at(-1)!;
    expect(meanwhile.waiting).toBe(1);
    expect(meanwhile.hits.some((entry) => entry.machine === mock.MOCK_LAPTOP)).toBe(true);
    expect(meanwhile.hits.some((entry) => entry.machine === mock.MOCK_WORKSHOP)).toBe(false);
    expect(meanwhile.failed).toEqual(["Server could not be searched: Server stopped answering."]);
    const found = await searching;
    expect(found.waiting).toBe(0);
    expect(found.hits.some((entry) => entry.machine === mock.MOCK_WORKSHOP)).toBe(true);
    expect(found.hits.some((entry) => entry.machine === mock.MOCK_SERVER)).toBe(false);
    expect(found.failed).toEqual(["Server could not be searched: Server stopped answering."]);
  });

  it("searches only the computer the list is narrowed to", async () => {
    const { store, mock, asked } = await openWithOthers();
    store.chooseMachineFilter(mock.MOCK_LAPTOP);
    asked.length = 0;
    const found = await store.searchEverywhere("the", false);
    expect(found.hits.length).toBeGreaterThan(0);
    expect(found.hits.every((entry) => entry.machine === mock.MOCK_LAPTOP)).toBe(true);
    expect(asked.filter((entry) => kindOf(entry.req) === "search").map((entry) => entry.machine)).toEqual([mock.MOCK_LAPTOP]);

    store.chooseMachineFilter(HERE);
    const here = await store.searchEverywhere("the", false);
    expect(here.hits.every((entry) => entry.machine === null)).toBe(true);
    store.chooseMachineFilter(ALL);
  });

  it("names a computer that is off without a copy at once, without asking it", async () => {
    const { store, mock, asked } = await openWithOthers();
    switches().server("off");
    await tick(200);
    asked.length = 0;
    const found = await store.searchEverywhere("the", false);
    expect(found.failed).toEqual(["Server could not be searched: it is off, and Connect has no copy of its conversations."]);
    expect(asked.some((entry) => kindOf(entry.req) === "search" && entry.machine === mock.MOCK_SERVER)).toBe(false);
  });

  it("puts the newest first, and keeps each computer's order among equals", () => {
    const merged = mergeHits([
      [hit(null, "a", "2026-11-18T10:00:00Z"), hit(null, "b", "2026-11-18T08:00:00Z")],
      [hit("s", "c", "2026-11-18T09:00:00Z"), hit("s", "d", "2026-11-18T08:00:00Z")],
    ]);
    expect(merged.map((entry) => entry.thread)).toEqual(["a", "c", "b", "d"]);
    expect(notSearched({ name: "Server", reach: "up", online: true, why: null }, "It took too long.")).toBe(
      "Server could not be searched: It took too long.",
    );
  });
});
