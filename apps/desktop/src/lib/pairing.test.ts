// Settings → Connect → Add a device: who is offered it, the code as the
// page draws it, Copy, the dialog's steps; and the stand-in's side of it.

import { beforeAll, describe, expect, it, vi } from "vitest";

import {
  choose,
  codePath,
  codeSize,
  copyLink,
  failed,
  joinedWords,
  KINDS,
  lastingWords,
  made,
  making,
  mayAddDevice,
  ON_COMPUTER,
  ON_PHONE,
  QUIET,
  seen,
  START,
  ticked,
  type Adding,
} from "./pairing";
import type { ConnectDevice, ConnectInfo, ConnectPairing } from "./types";

type Mock = typeof import("./mock");
interface Switches {
  rights(to: "everything" | "look"): string;
  connect(to: "up" | "down" | "stopped"): string;
  paired(name?: string): string;
}
let mock: Mock;
const switches = () => (globalThis as unknown as { octetMock: Switches }).octetMock;

beforeAll(async () => {
  // The stand-in is made for a browser: it reads the page's address.
  vi.stubGlobal("location", { search: "" });
  mock = await import("./mock");
});

const joined = (rights: ConnectInfo["rights"]): ConnectInfo => ({
  joined: { address: "wss://server.example.ts.net", name: "This PC", device: "d_pc", machine: true },
  state: "up",
  why: null,
  rights,
  hub: false,
  machines: [],
  shared: null,
  secrets: null,
});

const device = (id: string, name: string): ConnectDevice => ({
  id,
  name,
  machine: false,
  rights: "everything",
  added: "2026-11-18T10:00:00Z",
  last_seen: null,
  online: true,
});

/** Every square a path covers, as "x,y" in the code's units (the border included). */
function covered(path: string): string[] {
  const out: string[] = [];
  const parts = path.match(/M\d+ \d+h\d+v1h-\d+z/g) ?? [];
  expect(parts.join("")).toBe(path);
  for (const part of parts) {
    const [, x, y, run, back] = /M(\d+) (\d+)h(\d+)v1h-(\d+)z/.exec(part)!.map(Number) as [number, number, number, number, number];
    expect(back).toBe(run);
    for (let at = x; at < x + run; at += 1) out.push(`${at},${y}`);
  }
  return out;
}

/** Whether the code has its three corner marks: a dark ring of 7, a light one, a dark 3 × 3. */
function hasCornerMarks(squares: boolean[][]): boolean {
  const n = squares.length;
  const mark = (top: number, left: number) => {
    for (let y = 0; y < 7; y += 1) {
      for (let x = 0; x < 7; x += 1) {
        const ring = Math.max(Math.abs(x - 3), Math.abs(y - 3));
        if (squares[top + y]![left + x] !== (ring !== 2)) return false;
      }
    }
    return true;
  };
  return mark(0, 0) && mark(0, n - 7) && mark(n - 7, 0);
}

const pairing = (squares: boolean[][], minutes: number | null = 5): ConnectPairing => ({
  link: "octet://join/c2VjcmV0",
  expires: "2026-11-18T10:05:00Z",
  minutes,
  squares,
});

describe("who is offered Add a device", () => {
  it("is only a device that may do everything", () => {
    expect(mayAddDevice(joined("everything"))).toBe(true);
    expect(mayAddDevice(joined("look"))).toBe(false);
    // Not yet up (Connect has not said), and not joined.
    expect(mayAddDevice(joined(null))).toBe(false);
    expect(mayAddDevice({ ...joined("everything"), joined: null })).toBe(false);
    expect(mayAddDevice(null)).toBe(false);
  });

  it("says the two kinds in the page's words", () => {
    expect(KINDS.map((kind) => [kind.label, kind.look])).toEqual([
      ["May do everything", false],
      ["May only look", true],
    ]);
  });
});

describe("the code as the page draws it", () => {
  it("covers exactly the dark squares, inside a light border", () => {
    const squares = [
      [true, true, false],
      [false, true, true],
      [true, false, true],
    ];
    expect(codeSize(squares)).toBe(3 + 2 * QUIET);
    expect(codePath(squares)).toBe("M4 4h2v1h-2zM5 5h2v1h-2zM4 6h1v1h-1zM6 6h1v1h-1z");
    expect(covered(codePath(squares)).sort()).toEqual(["4,4", "5,4", "5,5", "6,5", "4,6", "6,6"].sort());
    expect(codePath([[false]])).toBe("");
  });

  it("draws the stand-in's code with the right number of squares", async () => {
    const api = mock.mockBackend();
    const got = await api.connectPair(false);
    const n = got.squares.length;
    // A real code's size, square, and its corner marks.
    expect((n - 17) % 4).toBe(0);
    expect(got.squares.every((row) => row.length === n)).toBe(true);
    expect(hasCornerMarks(got.squares)).toBe(true);
    const dark = got.squares.flatMap((row, y) => row.flatMap((square, x) => (square ? [`${x + QUIET},${y + QUIET}`] : [])));
    const drawn = covered(codePath(got.squares));
    expect(drawn.length).toBe(dark.length);
    expect(new Set(drawn)).toEqual(new Set(dark));
    // Nothing on the border.
    expect(drawn.every((at) => at.split(",").map(Number).every((v) => v >= QUIET && v < n + QUIET))).toBe(true);
  });
});

describe("the words", () => {
  it("say that it works once and for how long", () => {
    expect(lastingWords(5)).toBe("It works once, for 5 minutes.");
    expect(lastingWords(1)).toBe("It works once, for 1 minute.");
    expect(lastingWords(null)).toBe("It works once, for a few minutes.");
    expect(ON_PHONE).toBe("On your phone: open Octet and point it at this code.");
    expect(ON_COMPUTER).toBe("On another computer: open Octet → Settings → Connect, and paste the link there.");
    expect(joinedWords("Phone", false)).toBe("Phone has joined your Connect.");
    expect(joinedWords("Phone", true)).toBe("Phone has joined your Connect. It may only look.");
  });
});

describe("the dialog's steps", () => {
  const squares = [[true]];
  const before = [device("d_pc", "This PC"), device("d_server", "Server")];

  it("goes from the choice to the code, and Copy copies exactly the link", async () => {
    let adding: Adding = choose(START, true);
    expect(adding).toEqual({ step: "choose", look: true, problem: null });
    adding = making(adding);
    expect(adding).toEqual({ step: "making", look: true });
    adding = made(adding, pairing(squares), before, 1_000);
    expect(adding).toMatchObject({ step: "shown", look: true, known: ["d_pc", "d_server"], until: 1_000 + 5 * 60_000 });

    const written: string[] = [];
    expect(await copyLink(adding, { writeText: async (text) => void written.push(text) })).toBe(true);
    expect(written).toEqual(["octet://join/c2VjcmV0"]);
    // A clipboard that says no, and nothing to copy.
    expect(await copyLink(adding, { writeText: () => Promise.reject(new Error("no")) })).toBe(false);
    expect(await copyLink(START, { writeText: async (text) => void written.push(text) })).toBe(false);
    expect(written).toHaveLength(1);
  });

  it("ends when the device list grows, and forgets the link", () => {
    const shown = made(making(START), pairing(squares), before, 0);
    // The same list, or one with a device less: still waiting.
    expect(seen(shown, before)).toBe(shown);
    expect(seen(shown, before.slice(0, 1))).toBe(shown);
    const after = seen(shown, [...before, device("d_phone", "Sam's phone")]);
    expect(after).toEqual({ step: "joined", look: false, name: "Sam's phone" });
    expect(JSON.stringify(after)).not.toContain("octet://join/");
  });

  it("is not good any more when its time is up, and Make another drops the old link", () => {
    const shown = made(making(START), pairing(squares), before, 0);
    expect(ticked(shown, 5 * 60_000 - 1)).toBe(shown);
    const over = ticked(shown, 5 * 60_000);
    expect(over).toEqual({ step: "over", look: false });
    // Not known how long: shown until Connect says no.
    const unknown = made(making(START), pairing(squares, null), before, 0);
    expect(ticked(unknown, 10 * 60 * 60_000)).toBe(unknown);
    // Make another: asking again, with nothing of the old link.
    const again = making(shown);
    expect(again).toEqual({ step: "making", look: false });
    expect(JSON.stringify(again)).not.toContain("octet://join/");
  });

  it("goes back to the choice with Connect's sentence when no link comes", () => {
    const back = failed(making(choose(START, true)), "This device may only look.");
    expect(back).toEqual({ step: "choose", look: true, problem: "This device may only look." });
    // Closing starts afresh: nothing of a link is kept.
    expect(JSON.stringify(START)).not.toContain("octet://");
  });
});

describe("the stand-in", () => {
  it("hands a device that may do everything a link, and a new device joins with it", async () => {
    const api = mock.mockBackend();
    const got = await api.connectPair(true);
    expect(got.link).toBe(mock.MOCK_PAIR_LINK);
    expect(got.link.startsWith("octet://join/")).toBe(true);
    expect(got.minutes).toBe(5);
    expect(Date.parse(got.expires)).toBeGreaterThan(Date.now());

    const before = await api.connectDevices();
    let adding = made(making(choose(START, true)), got, before, Date.now());
    expect(seen(adding, await api.connectDevices())).toBe(adding);
    expect(switches().paired()).toBe("Sam's new phone joined with the link.");
    const after = await api.connectDevices();
    expect(after).toHaveLength(before.length + 1);
    expect(after.at(-1)).toMatchObject({ name: "Sam's new phone", machine: false, rights: "look" });
    adding = seen(adding, after);
    expect(adding).toEqual({ step: "joined", look: true, name: "Sam's new phone" });
    // The link works once.
    expect(switches().paired()).toContain("No pairing link was made");
  });

  it("refuses a device that may only look, and one that is not connected, with Connect's sentence", async () => {
    const api = mock.mockBackend();
    switches().rights("look");
    await expect(api.connectPair(false)).rejects.toThrow("This device may only look.");
    switches().rights("everything");
    switches().connect("stopped");
    await expect(api.connectPair(false)).rejects.toThrow("removed from Connect");
    switches().connect("up");
    await expect(api.connectPair(false)).resolves.toMatchObject({ minutes: 5 });
  });
});
