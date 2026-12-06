// The list on a phone: computers that answer close together at the start
// appear together, and the line that says "connected" and "up to date" apart.

import { describe, expect, it } from "vitest";

import { NONE_ON, PHONE_TRYING } from "./phone";
import { CATCHING_UP, listLine, NOT_HELD, Together, TOGETHER_MS, UP_TO_DATE, type Source } from "./together";

const here = (answered: boolean): Source => ({ id: "", answered });
const machine = (id: string, answered: boolean): Source => ({ id, answered });

describe("the list at the start", () => {
  it("waits, without a deadline, while nothing has answered", () => {
    const start = new Together();
    expect(start.see([here(false), machine("pc", false)], 0)).toEqual({ holding: true, wakeAt: null });
    expect(start.see([here(false), machine("pc", false)], 60_000)).toEqual({ holding: true, wakeAt: null });
  });

  it("shows everything at once when every computer answered within two seconds of the first", () => {
    const start = new Together();
    expect(start.see([here(true), machine("pc", false), machine("server", false)], 1000)).toEqual({
      holding: true,
      wakeAt: 1000 + TOGETHER_MS,
    });
    expect(start.see([here(true), machine("pc", true), machine("server", false)], 1800)).toEqual({
      holding: true,
      wakeAt: 1000 + TOGETHER_MS,
    });
    expect(start.see([here(true), machine("pc", true), machine("server", true)], 2900)).toEqual(NOT_HELD);
  });

  it("shows what is there two seconds after the first answer; a later one comes on its own", () => {
    const start = new Together();
    expect(start.see([here(true), machine("slow", false)], 500).holding).toBe(true);
    expect(start.see([here(true), machine("slow", false)], 500 + TOGETHER_MS - 1).holding).toBe(true);
    expect(start.see([here(true), machine("slow", false)], 500 + TOGETHER_MS)).toEqual(NOT_HELD);
    // From then on nothing is held: not when the slow one answers, not when a computer is reached anew.
    expect(start.see([here(true), machine("slow", true)], 9000)).toEqual(NOT_HELD);
    expect(start.see([here(true), machine("slow", true), machine("new", false)], 9100)).toEqual(NOT_HELD);
  });

  it("does not wait for anything when the only place asked has answered", () => {
    const start = new Together();
    expect(start.see([here(true)], 0)).toEqual(NOT_HELD);
  });

  it("never hides the list again, also not while reconnecting", () => {
    const start = new Together();
    expect(start.see([here(true), machine("pc", true)], 0)).toEqual(NOT_HELD);
    // Connect went away and came back: nothing answered anew yet.
    expect(start.see([here(false), machine("pc", false)], 30_000)).toEqual(NOT_HELD);
    expect(start.see([], 31_000)).toEqual(NOT_HELD);
  });

  it("takes in a computer that is reached during the wait, still within the two seconds", () => {
    const again = new Together();
    expect(again.see([machine("pc", true), machine("laptop", false)], 0).holding).toBe(true);
    // The server is reached meanwhile: it is waited for too, but not beyond the two seconds.
    expect(again.see([machine("pc", true), machine("laptop", true), machine("server", false)], 900).holding).toBe(true);
    expect(again.see([machine("pc", true), machine("laptop", true), machine("server", false)], TOGETHER_MS)).toEqual(NOT_HELD);
  });
});

describe("the line at the top of the list", () => {
  const facts = { trying: false, noneOn: false, catchingUp: false, bannerBeside: false };

  it("says connected and up to date apart", () => {
    expect(listLine(facts)).toEqual({ text: UP_TO_DATE, mark: "ok" });
    expect(listLine({ ...facts, catchingUp: true })).toEqual({ text: CATCHING_UP, mark: "busy" });
  });

  it("says, with the page's own sentences, that the phone is not connected or that none is on", () => {
    expect(listLine({ ...facts, trying: true, catchingUp: true })).toEqual({ text: PHONE_TRYING, mark: "busy" });
    expect(listLine({ ...facts, noneOn: true })).toEqual({ text: NONE_ON, mark: "away" });
  });

  it("leaves those two to the banner when it is on screen beside the list", () => {
    const wide = { ...facts, bannerBeside: true };
    expect(listLine({ ...wide, trying: true })).toBeNull();
    expect(listLine({ ...wide, noneOn: true })).toBeNull();
    expect(listLine(wide)).toEqual({ text: UP_TO_DATE, mark: "ok" });
  });
});
