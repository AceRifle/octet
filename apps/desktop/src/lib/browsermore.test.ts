import { afterEach, describe, expect, it, vi } from "vitest";

import {
  fileNameOf,
  findCount,
  folderOf,
  nearestZoom,
  paneKey,
  pretendSavesFiles,
  savesFiles,
  shotHost,
  shotName,
  ZOOM_LEVELS,
  zoomIn,
  zoomOf,
  zoomOut,
  zoomWords,
} from "./browsermore";
import type { KeyLike } from "./browser";

describe("the zoom", () => {
  it("has T3 Code's levels", () => {
    expect([...ZOOM_LEVELS]).toEqual([25, 33, 50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300, 400, 500]);
  });

  it("takes the nearest level, the lower of two as near, as the engine does", () => {
    expect(nearestZoom(100)).toBe(100);
    expect(nearestZoom(130)).toBe(125);
    expect(nearestZoom(137.5)).toBe(125);
    expect(nearestZoom(138)).toBe(150);
    expect(nearestZoom(10)).toBe(25);
    expect(nearestZoom(9000)).toBe(500);
    expect(nearestZoom(Number.NaN)).toBe(100);
  });

  it("reads the state's zoom, missing as 100", () => {
    expect(zoomOf(null)).toBe(100);
    expect(zoomOf({})).toBe(100);
    expect(zoomOf({ zoom: 150 })).toBe(150);
    expect(zoomOf({ zoom: 0 })).toBe(100);
  });

  it("steps up and down through every level, and stops at the ends", () => {
    const up: number[] = [];
    for (let now: number | null = 25; now !== null; now = zoomIn(now)) up.push(now);
    expect(up).toEqual([...ZOOM_LEVELS]);
    const down: number[] = [];
    for (let now: number | null = 500; now !== null; now = zoomOut(now)) down.push(now);
    expect(down).toEqual([...ZOOM_LEVELS].reverse());
    expect(zoomIn(500)).toBeNull();
    expect(zoomOut(25)).toBeNull();
    // From a number between levels: from its nearest.
    expect(zoomIn(130)).toBe(150);
    expect(zoomOut(130)).toBe(110);
  });

  it("says the percent as T3 Code's menu and indicator do", () => {
    expect(zoomWords(125)).toBe("125%");
    expect(zoomWords(33)).toBe("33%");
  });
});

describe("the pane's shortcuts", () => {
  const key = (over: Partial<KeyLike>): KeyLike => ({ key: "", ctrlKey: false, altKey: false, metaKey: false, shiftKey: false, ...over });

  it("finds with Ctrl+F and hard reloads with Ctrl+Shift+R (Cmd on a Mac)", () => {
    expect(paneKey(key({ key: "f", code: "KeyF", ctrlKey: true }))).toBe("find");
    expect(paneKey(key({ key: "f", code: "KeyF", metaKey: true }))).toBe("find");
    expect(paneKey(key({ key: "R", code: "KeyR", ctrlKey: true, shiftKey: true }))).toBe("hard_reload");
    // Another layout's letter on the same key.
    expect(paneKey(key({ key: "а", code: "KeyF", ctrlKey: true }))).toBe("find");
  });

  it("zooms with Ctrl+plus, Ctrl+minus and Ctrl+0, the number pad's too", () => {
    expect(paneKey(key({ key: "=", code: "Equal", ctrlKey: true }))).toBe("zoom_in");
    expect(paneKey(key({ key: "+", code: "Equal", ctrlKey: true, shiftKey: true }))).toBe("zoom_in");
    expect(paneKey(key({ key: "+", code: "NumpadAdd", ctrlKey: true }))).toBe("zoom_in");
    expect(paneKey(key({ key: "-", code: "Minus", ctrlKey: true }))).toBe("zoom_out");
    expect(paneKey(key({ key: "-", code: "NumpadSubtract", ctrlKey: true }))).toBe("zoom_out");
    expect(paneKey(key({ key: "0", code: "Digit0", ctrlKey: true }))).toBe("zoom_reset");
    expect(paneKey(key({ key: "0", code: "Numpad0", ctrlKey: true }))).toBe("zoom_reset");
  });

  it("leaves everything else to the page and the app", () => {
    expect(paneKey(key({ key: "f" }))).toBeNull();
    expect(paneKey(key({ key: "r", code: "KeyR", ctrlKey: true }))).toBeNull();
    expect(paneKey(key({ key: "F", code: "KeyF", ctrlKey: true, shiftKey: true }))).toBeNull();
    expect(paneKey(key({ key: "f", code: "KeyF", ctrlKey: true, altKey: true }))).toBeNull();
    // AltGr makes characters: never a shortcut.
    expect(paneKey(key({ key: "0", code: "Digit0", ctrlKey: true, altGraph: true }))).toBeNull();
    expect(paneKey(key({ key: "1", code: "Digit1", ctrlKey: true }))).toBeNull();
  });
});

describe("the find bar's counter", () => {
  it("says which match of how many, as T3 Code's", () => {
    expect(findCount("apple", { matches: 3, current: 2 })).toEqual({ label: "2/3", none: false, steps: true });
    expect(findCount("apple", { matches: 3, current: 1 })).toEqual({ label: "1/3", none: false, steps: true });
  });

  it("says 0/0 in red when nothing was found, and nothing without text or an answer", () => {
    expect(findCount("zebra", { matches: 0, current: 0 })).toEqual({ label: "0/0", none: true, steps: false });
    expect(findCount("zebra", { matches: 0, current: 3 })).toEqual({ label: "0/0", none: true, steps: false });
    expect(findCount("", { matches: 3, current: 1 })).toEqual({ label: "", none: false, steps: false });
    expect(findCount("apple", null)).toEqual({ label: "", none: false, steps: false });
  });
});

describe("the screenshot's file name", () => {
  it("is the page's host made safe for a file name, then the date and time", () => {
    const at = new Date(2026, 11, 1, 9, 5, 7);
    expect(shotName("https://www.example.com/a/b?c=1", at)).toBe("www.example.com 2026-12-01 09.05.07.png");
    expect(shotName("http://localhost:3000/", at)).toBe("localhost-3000 2026-12-01 09.05.07.png");
    expect(shotName("http://[::1]:8080/", at)).toBe("[--1]-8080 2026-12-01 09.05.07.png");
  });

  it("says page when the address has no host", () => {
    expect(shotHost("about:blank")).toBe("page");
    expect(shotHost("data:text/html,hi")).toBe("page");
    expect(shotHost("not an address")).toBe("page");
    expect(shotHost("file:///C:/x.html")).toBe("page");
  });

  it("never holds a folder or a character Windows refuses", () => {
    for (const url of ["http://a.com:1/", "http://user:pw@host.test:9/", "http://xn--bcher-kva.example/"]) {
      expect(shotHost(url)).not.toMatch(/[<>:"/\\|?*]/);
    }
    expect(shotHost(`http://${"a".repeat(80)}.com/`).length).toBeLessThanOrEqual(60);
  });

  it("names the file and its folder from where it was saved", () => {
    expect(fileNameOf("C:\\Users\\pat\\Pictures\\Octet\\x 2026.png")).toBe("x 2026.png");
    expect(fileNameOf("/home/sam/Pictures/Octet/y.png")).toBe("y.png");
    expect(folderOf("C:\\Users\\pat\\Pictures\\Octet\\x.png")).toBe("C:\\Users\\pat\\Pictures\\Octet");
  });
});

describe("where the camera shows", () => {
  afterEach(() => {
    pretendSavesFiles(false);
    vi.unstubAllGlobals();
  });

  it("only in the program on a computer, or the dev page pretending to be one", () => {
    vi.stubGlobal("window", {});
    expect(savesFiles(true)).toBe(false);
    pretendSavesFiles(true);
    expect(savesFiles(true)).toBe(true);
    expect(savesFiles(false)).toBe(false);
    pretendSavesFiles(false);
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
    expect(savesFiles(true)).toBe(true);
    // The phone app: never.
    expect(savesFiles(false)).toBe(false);
  });
});
