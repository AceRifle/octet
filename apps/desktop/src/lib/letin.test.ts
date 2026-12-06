// Letting devices into Connect, without a screen: every sentence a device
// that waits, the dialog, and Settings → Connect show; which request the
// dialog shows (one at a time, Escape, a request that goes away, Add a
// device); the devices list, waiting ones first.

import { describe, expect, it } from "vitest";

import {
  ALWAYS_LET_IN,
  askCode,
  askKey,
  askNotice,
  asideStill,
  asksOf,
  askTitle,
  askWhat,
  deviceAsks,
  dialogAsk,
  gateWords,
  HAVE_TO_BE_LET_IN,
  IN_AT_ONCE,
  LET_IN,
  newAsks,
  REFUSE,
  refusedWords,
  shortTime,
  shownAsk,
  spokenCode,
  triesWords,
  WAITING_CHECK,
  WAITING_TITLE,
  waitingCode,
  waitingFirst,
} from "./letin";
import { deviceWords } from "./machines";
import { seen, made, making, START } from "./pairing";
import type { ConnectAsking, ConnectDevice, ConnectGate, ConnectInfo } from "./types";

const joined = (patch: Partial<ConnectInfo> = {}): ConnectInfo => ({
  joined: { address: "wss://server.example.ts.net", name: "This PC", device: "d_pc", machine: true },
  state: "up",
  why: null,
  rights: "everything",
  hub: false,
  machines: [],
  shared: null,
  secrets: null,
  code: null,
  asking: [],
  refused: null,
  ...patch,
});
const notJoined = (refused: string | null = null): ConnectInfo => ({
  ...joined(),
  joined: null,
  state: "none",
  rights: null,
  refused,
});

const ask = (device: string, name: string, patch: Partial<ConnectAsking> = {}): ConnectAsking => ({
  device,
  name,
  machine: true,
  rights: "everything",
  code: "K7QM-2XFD",
  since: "2026-11-24T14:02:00Z",
  ...patch,
});

const device = (id: string, name: string, patch: Partial<ConnectDevice> = {}): ConnectDevice => ({
  id,
  name,
  machine: false,
  rights: "everything",
  added: "2026-11-18T10:00:00Z",
  last_seen: null,
  online: true,
  ...patch,
});

describe("a device that waits to be let in", () => {
  it("says so, with its code and one sentence", () => {
    expect(WAITING_TITLE).toBe("Waiting to be let in");
    expect(WAITING_CHECK).toBe("Check that the device you let it in from shows this same code.");
    expect(waitingCode(joined({ state: "waiting", code: "K7QM-2XFD", rights: null }))).toBe("K7QM-2XFD");
    // The code stays while the line is down meanwhile.
    expect(waitingCode(joined({ state: "down", code: "K7QM-2XFD", rights: null }))).toBe("K7QM-2XFD");
    // In, or never asked to wait, or from an older program: not waiting.
    expect(waitingCode(joined())).toBeNull();
    const older = joined();
    delete older.code;
    expect(waitingCode(older)).toBeNull();
    expect(waitingCode(notJoined())).toBeNull();
    expect(waitingCode(null)).toBeNull();
  });

  it("reads its code out letter by letter", () => {
    expect(spokenCode("K7QM-2XFD")).toBe("K 7 Q M, 2 X F D");
  });

  it("once refused or too late, is back at the join screen with Connect's sentence", () => {
    expect(refusedWords(notJoined("This device was not let in."))).toBe("This device was not let in.");
    expect(refusedWords(notJoined("Nobody let this device in within ten minutes. Ask for a new pairing link."))).toBe(
      "Nobody let this device in within ten minutes. Ask for a new pairing link.",
    );
    expect(refusedWords(notJoined())).toBeNull();
    // (Joined again: not said any more.)
    expect(refusedWords(joined({ refused: "This device was not let in." }))).toBeNull();
    expect(refusedWords(null)).toBeNull();
  });
});

describe("letting a device in", () => {
  it("names who wants what, and the code to check", () => {
    const laptop = ask("d_l", "Sam's laptop");
    expect(askTitle(laptop)).toBe("Sam's laptop wants to come in");
    expect(askWhat(laptop)).toBe("It is a computer that runs threads, and asks to do everything.");
    expect(askWhat(ask("d_t", "Tablet", { machine: false, rights: "look" }))).toBe(
      "It is a window onto your computers, and asks only to look.",
    );
    expect(askWhat(ask("d_p", "Phone", { machine: false }))).toBe("It is a window onto your computers, and asks to do everything.");
    expect(askCode("K7QM-2XFD")).toBe("Its code: K7QM-2XFD. Let it in only if that device shows this same code.");
    expect([LET_IN, REFUSE]).toEqual(["Let in", "Refuse"]);
    expect(askNotice(laptop)).toBe("Sam's laptop wants to come in.");
  });

  it("says it otherwise for a device that is in and asks to do everything", () => {
    const tablet = ask("d_t", "Kitchen tablet", { machine: false, already_in: true });
    expect(askTitle(tablet)).toBe("Kitchen tablet wants to be let do everything");
    expect(askWhat(tablet)).toBe("It is a window onto your computers, in your Connect already, and may only look. It asks to do everything.");
    expect(askNotice(tablet)).toBe("Kitchen tablet wants to be let do everything.");
  });

  it("never says approve", () => {
    const words = [
      WAITING_TITLE,
      WAITING_CHECK,
      askTitle(ask("d", "X")),
      askWhat(ask("d", "X")),
      askCode("K7QM-2XFD"),
      LET_IN,
      REFUSE,
      ALWAYS_LET_IN,
      HAVE_TO_BE_LET_IN,
      IN_AT_ONCE,
    ].join(" ");
    expect(words.toLowerCase()).not.toMatch(/approv/);
  });

  it("is only for a device that may do everything, of a Connect that tells it", () => {
    const two = [ask("d_1", "One"), ask("d_2", "Two")];
    expect(asksOf(joined({ asking: two }))).toEqual(two);
    expect(asksOf(joined({ asking: two, rights: "look" }))).toEqual([]);
    expect(asksOf(notJoined())).toEqual([]);
    expect(asksOf(null)).toEqual([]);
    // An older program says nothing of it.
    const older = joined();
    delete older.asking;
    expect(asksOf(older)).toEqual([]);
  });

  it("shows two requests one at a time, the first first", () => {
    const first = ask("d_1", "One", { code: "AAAA-1111" });
    const second = ask("d_2", "Two", { code: "BBBB-2222" });
    expect(shownAsk([first, second], [])).toBe(first);
    // Decided (or put aside): the next one.
    expect(shownAsk([first, second], [askKey(first)])).toBe(second);
    expect(shownAsk([second], [])).toBe(second);
    expect(shownAsk([first, second], [askKey(first), askKey(second)])).toBeNull();
    expect(shownAsk([], [])).toBeNull();
  });

  it("closes with Escape without deciding: that request waits in the list, and asks again with a new code", () => {
    const first = ask("d_1", "One", { code: "AAAA-1111" });
    const aside = [askKey(first)];
    expect(shownAsk([first], aside)).toBeNull();
    // The same device asking again later (a new code) is a new request.
    const again = { ...first, code: "CCCC-3333" };
    expect(shownAsk([again], aside)).toBe(again);
  });

  it("takes the dialog away with a request that goes away", () => {
    const first = ask("d_1", "One", { code: "AAAA-1111" });
    const second = ask("d_2", "Two", { code: "BBBB-2222" });
    const view = { phase: "ready", connect: joined({ asking: [first, second] }), askAside: [], pairingOpen: false };
    expect(dialogAsk(view)).toBe(first);
    expect(dialogAsk({ ...view, connect: joined({ asking: [second] }) })).toBe(second);
    expect(dialogAsk({ ...view, connect: joined({ asking: [] }) })).toBeNull();
    // What was put aside and does not ask any more is forgotten.
    expect(asideStill([askKey(first), askKey(second)], [second])).toEqual([askKey(second)]);
  });

  it("shows no dialog of its own while Add a device is open, nor before the page is ready", () => {
    const view = { phase: "ready", connect: joined({ asking: [ask("d_1", "One")] }), askAside: [], pairingOpen: true };
    expect(dialogAsk(view)).toBeNull();
    expect(dialogAsk({ ...view, pairingOpen: false, phase: "starting" })).toBeNull();
    expect(dialogAsk({ ...view, pairingOpen: false })).not.toBeNull();
  });

  it("tells each request once in a notification", () => {
    const first = ask("d_1", "One", { code: "AAAA-1111" });
    const second = ask("d_2", "Two", { code: "BBBB-2222" });
    expect(newAsks([], [first])).toEqual([first]);
    expect(newAsks([first], [first, second])).toEqual([second]);
    expect(newAsks([first, second], [second])).toEqual([]);
  });
});

describe("the devices list", () => {
  it("lists those that wait first, the one that asked first first, with the dialog's words", () => {
    const waiting = (code: string, since: string) => ({ code, since, rights: "everything" as const });
    const list = [
      device("d_pc", "This PC", { machine: true }),
      device("d_late", "Late", { waiting: waiting("BBBB-2222", "2026-11-24T14:05:00Z") }),
      device("d_phone", "Phone"),
      device("d_early", "Early", { waiting: waiting("AAAA-1111", "2026-11-24T14:01:00Z") }),
    ];
    expect(waitingFirst(list).map((one) => one.name)).toEqual(["Early", "Late", "This PC", "Phone"]);
    expect(deviceAsks(list[3]!)).toEqual({
      device: "d_early",
      name: "Early",
      machine: false,
      rights: "everything",
      code: "AAAA-1111",
      since: "2026-11-24T14:01:00Z",
      already_in: undefined,
    });
    expect(deviceAsks(list[0]!)).toBeNull();
    expect(deviceWords(list[3]!)).toBe("Only a window · asks to do everything · waiting to be let in, code AAAA-1111");
    const raise = device("d_t", "Tablet", {
      rights: "look",
      waiting: { code: "CCCC-3333", since: "2026-11-24T14:01:00Z", rights: "everything", already_in: true },
    });
    expect(deviceWords(raise)).toBe("Only a window · may only look, asks to do everything · waiting to be let in, code CCCC-3333");
  });

  it("does not count a device that still waits as having come in with the link", () => {
    const pairing = { link: "octet://join/x", expires: "2026-11-24T14:10:00Z", minutes: 5, squares: [[true]] };
    const shown = made(making(START), pairing, [device("d_pc", "This PC")], 0);
    const waits = device("d_new", "New", { waiting: { code: "AAAA-1111", since: "2026-11-24T14:01:00Z", rights: "everything" } });
    expect(seen(shown, [device("d_pc", "This PC"), waits]).step).toBe("shown");
    expect(seen(shown, [device("d_pc", "This PC"), { ...waits, waiting: null }])).toMatchObject({ step: "joined", name: "New" });
  });
});

describe("how new devices come in, under the address", () => {
  const gate = (patch: Partial<ConnectGate>): ConnectGate => ({ approval: null, public: null, tries: null, ...patch });

  it("says it as far as it is known", () => {
    expect(gateWords(gate({ public: true, approval: true }))).toBe(
      "Connect is on a public address, so new devices always have to be let in.",
    );
    expect(gateWords(gate({ public: false, approval: true }))).toBe("New devices have to be let in after they use their pairing link.");
    expect(gateWords(gate({ public: false, approval: false }))).toBe("New devices are in as soon as they use their pairing link.");
    // Not known here (not the computer Connect runs on), or an older Connect: nothing.
    expect(gateWords(gate({}))).toBeNull();
    expect(gateWords(null)).toBeNull();
  });

  it("counts the refused tries of the last day, and says nothing when there were none", () => {
    const now = new Date(2026, 10, 24, 16, 30).getTime();
    const at = new Date(2026, 10, 24, 14, 2).toISOString();
    expect(triesWords(gate({ tries: { day: 7, last: at, from: "203.0.113.9" } }), now)).toBe(
      "Refused tries in the last day: 7 (the last one 14:02 from 203.0.113.9)",
    );
    expect(triesWords(gate({ tries: { day: 1, last: at } }), now)).toBe("Refused tries in the last day: 1 (the last one 14:02)");
    expect(triesWords(gate({ tries: { day: 2 } }), now)).toBe("Refused tries in the last day: 2");
    expect(triesWords(gate({ tries: { day: 0 } }), now)).toBeNull();
    expect(triesWords(gate({}), now)).toBeNull();
    expect(triesWords(null, now)).toBeNull();
  });

  it("names the day of a try that was yesterday", () => {
    const now = new Date(2026, 10, 24, 9, 0).getTime();
    expect(shortTime(new Date(2026, 10, 23, 22, 5).toISOString(), now)).toBe("Nov 23, 22:05");
    expect(shortTime(new Date(2026, 10, 24, 8, 7).toISOString(), now)).toBe("08:07");
  });
});
