// The scanner of the pairing screen: reading a code out of pixels, what
// counts as a pairing link, and its steps.

import { beforeAll, describe, expect, it, vi } from "vitest";

import { QUIET } from "./pairing";
import {
  CAMERA_REFUSED,
  decodePixelsAsync,
  NO_CAMERA,
  NOT_A_PAIRING_CODE,
  OFF,
  readPairingLink,
  refused,
  seen,
  started,
  type Scan,
} from "./scan";
import { decodePixels } from "./scandecode";

type Mock = typeof import("./mock");
let mock: Mock;

beforeAll(async () => {
  // The stand-in is made for a browser: it reads the page's address.
  vi.stubGlobal("location", { search: "" });
  mock = await import("./mock");
});

/**
 * The squares of a code drawn into RGBA pixels as a screen shows them:
 * `scale` pixels a square, the light border round it, black on white (or
 * the other way round with `inverted`), the whole picture `margin` pixels
 * larger on every side in the page's dark grey.
 */
function draw(squares: boolean[][], scale: number, { inverted = false, margin = 0 } = {}) {
  const size = squares.length + 2 * QUIET;
  const width = size * scale + 2 * margin;
  const data = new Uint8ClampedArray(width * width * 4);
  for (let y = 0; y < width; y += 1) {
    for (let x = 0; x < width; x += 1) {
      const inside = x >= margin && y >= margin && x < width - margin && y < width - margin;
      const row = Math.floor((y - margin) / scale) - QUIET;
      const column = Math.floor((x - margin) / scale) - QUIET;
      const dark = inside && (squares[row]?.[column] ?? false);
      const value = !inside ? 20 : dark !== inverted ? 0 : 255;
      const at = (y * width + x) * 4;
      data[at] = value;
      data[at + 1] = value;
      data[at + 2] = value;
      data[at + 3] = 255;
    }
  }
  return { data, width, height: width };
}

const squaresOf = (rows: readonly string[]) => rows.map((row) => [...row].map((square) => square === "#"));

/** A link as the program makes it (`Invite::link`): the JSON, URL-safe base64 without padding. */
function linkOf(said: unknown): string {
  const bytes = new TextEncoder().encode(JSON.stringify(said));
  const text = btoa(String.fromCharCode(...bytes));
  return `octet://join/${text.replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "")}`;
}

describe("reading a code out of a picture", () => {
  it("reads the stand-in's real code back as its link", async () => {
    const { data, width, height } = draw(squaresOf(mock.MOCK_PAIR_ROWS), 4);
    expect(decodePixels(data, width, height)).toBe(mock.MOCK_PAIR_LINK);
    expect(await decodePixelsAsync(data, width, height)).toBe(mock.MOCK_PAIR_LINK);
  });

  it("reads it small, with the page around it, and light on dark", () => {
    const rows = squaresOf(mock.MOCK_PAIR_ROWS);
    const small = draw(rows, 3, { margin: 40 });
    expect(decodePixels(small.data, small.width, small.height)).toBe(mock.MOCK_PAIR_LINK);
    const inverted = draw(rows, 4, { inverted: true });
    expect(decodePixels(inverted.data, inverted.width, inverted.height)).toBe(mock.MOCK_PAIR_LINK);
  });

  it("reads nothing out of a picture without a code", () => {
    const blank = draw([], 4, { margin: 60 });
    expect(decodePixels(blank.data, blank.width, blank.height)).toBeNull();
  });

  it("finds the stand-in's link to be a pairing link that leads to its Connect", () => {
    expect(readPairingLink(mock.MOCK_PAIR_LINK)).toEqual({
      link: mock.MOCK_PAIR_LINK,
      address: "wss://server.tail1234.ts.net",
      place: "server.tail1234.ts.net",
    });
  });
});

describe("what counts as a pairing link", () => {
  const good = { a: "wss://hub.example.ts.net:8443/connect", k: "a2V5", c: "Y29kZQ" };

  it("is octet://join/ with an address, a key and a code", () => {
    const link = linkOf(good);
    expect(readPairingLink(link)).toEqual({ link, address: good.a, place: "hub.example.ts.net:8443" });
    // Spaces around it (a copied line) do not matter; padding the program leaves out does not either.
    expect(readPairingLink(`  ${link}=\n`)?.link).toBe(`${link}=`);
    // `ws://` is allowed by the shape (the program allows it on the computer itself).
    expect(readPairingLink(linkOf({ ...good, a: "ws://127.0.0.1:7420" }))?.place).toBe("127.0.0.1:7420");
  });

  it("is nothing else", () => {
    const not = [
      "",
      "hello",
      "https://example.com",
      "https://octet.example/join/abc",
      "octet://join/",
      "octet://join/!!!",
      "octet://join/e30",
      "OCTET://JOIN/" + linkOf(good).slice("octet://join/".length),
      linkOf({ ...good, a: "https://hub.example" }),
      linkOf({ ...good, a: "wss://" }),
      linkOf({ ...good, k: "" }),
      linkOf({ ...good, c: "" }),
      linkOf({ a: good.a, k: good.k }),
      linkOf({ ...good, c: 7 }),
      linkOf([good.a, good.k, good.c]),
      "octet://join/bm90IGpzb24",
      mock.MOCK_PAIR_LINK.slice(0, 40),
    ];
    for (const text of not) expect(readPairingLink(text), text).toBeNull();
  });
});

describe("the scanner's steps", () => {
  const looking: Scan = { step: "looking", note: null };

  it("looks once the camera answers, and stops at a pairing link", () => {
    expect(started({ step: "starting" })).toEqual(looking);
    expect(started(OFF)).toEqual(OFF);
    const found = seen(looking, mock.MOCK_PAIR_LINK);
    expect(found).toEqual({ step: "found", found: readPairingLink(mock.MOCK_PAIR_LINK) });
    // Nothing more is taken once one was found, or while not looking.
    expect(seen(found, "octet://join/other")).toBe(found);
    expect(seen(OFF, mock.MOCK_PAIR_LINK)).toBe(OFF);
  });

  it("says once, quietly, that another code is not one, and keeps looking", () => {
    const after = seen(looking, "https://example.com/menu");
    expect(after).toEqual({ step: "looking", note: NOT_A_PAIRING_CODE });
    expect(seen(after, "WIFI:S:home;;")).toBe(after);
    // A pairing link seen afterwards still counts.
    expect(seen(after, mock.MOCK_PAIR_LINK).step).toBe("found");
  });

  it("says why there is no picture: refused, or no camera", () => {
    expect(refused(new DOMException("Permission denied", "NotAllowedError"))).toEqual({ step: "refused", why: CAMERA_REFUSED });
    expect(refused(new DOMException("Requested device not found", "NotFoundError"))).toEqual({ step: "refused", why: NO_CAMERA });
    expect(refused(new DOMException("Could not start video source", "NotReadableError"))).toEqual({ step: "refused", why: NO_CAMERA });
    expect(refused(new Error("getUserMedia is not there"))).toEqual({ step: "refused", why: NO_CAMERA });
  });
});
