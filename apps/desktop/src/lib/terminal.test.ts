import { describe, expect, it } from "vitest";

import { bytesOf, clampHeight, isNewPiece, PhoneKeys, tabNames, terminalsByThread, typedBetween } from "./terminal";
import type { TerminalInfo } from "./types";

function terminal(id: string, thread: string, shell = "PowerShell"): TerminalInfo {
  return { id, thread, cwd: "C:\\work", shell, cols: 80, rows: 24, started_at: "2026-01-01T00:00:00Z" };
}

describe("what a terminal printed", () => {
  it("is turned from base64 into its bytes", () => {
    expect([...bytesOf(btoa("PS C:\\> "))]).toEqual([...new TextEncoder().encode("PS C:\\> ")]);
    // Bytes that are not text on their own (half a character) stay as they are.
    expect([...bytesOf("w6U=")]).toEqual([0xc3, 0xa5]);
    expect([...bytesOf("4pw=")]).toEqual([0xe2, 0x9c]);
  });

  it("is nothing when it is not base64", () => {
    expect(bytesOf("not base64!").length).toBe(0);
    expect(bytesOf("").length).toBe(0);
  });

  it("is written once: a piece that was shown already is left out", () => {
    expect(isNewPiece(5, 4)).toBe(true);
    expect(isNewPiece(4, 4)).toBe(false);
    expect(isNewPiece(2, 4)).toBe(false);
    // An engine that does not number the pieces: everything is written.
    expect(isNewPiece(undefined, 4)).toBe(true);
    expect(isNewPiece(0, 4)).toBe(true);
  });
});

describe("the tabs of the terminals", () => {
  it("are named after the shell, numbered from the second one on", () => {
    expect(tabNames([{ shell: "PowerShell" }, { shell: "PowerShell" }, { shell: "bash" }, { shell: "PowerShell" }])).toEqual([
      "PowerShell",
      "PowerShell 2",
      "bash",
      "PowerShell 3",
    ]);
  });

  it("have a name also when the shell has none", () => {
    expect(tabNames([{ shell: "" }, { shell: "  " }])).toEqual(["Terminal", "Terminal 2"]);
  });
});

describe("the terminals of the threads", () => {
  it("are kept by thread, in the order they were opened", () => {
    const by = terminalsByThread([terminal("a", "one"), terminal("b", "two"), terminal("c", "one")]);
    expect(Object.keys(by)).toEqual(["one", "two"]);
    expect(by.one!.map((entry) => entry.id)).toEqual(["a", "c"]);
    expect(by.two!.map((entry) => entry.id)).toEqual(["b"]);
    expect(terminalsByThread([])).toEqual({});
  });
});

describe("keys on a phone", () => {
  const ime = { keyCode: 229, isComposing: false };

  it("are each written once, also when they come faster than xterm reads them", () => {
    // What the virtual phone's WebView gave for `adb shell input keyevent E C H`:
    // keydown 229, input (the letter added), keyup 229, keyup with the key, within 3 ms.
    const keys = new PhoneKeys();
    const sent: string[] = [];
    let text = "";
    for (const letter of "echo hi") {
      expect(keys.keydown(ime, text)).toBe(false);
      text += letter;
      const typed = keys.input(text);
      if (typed !== null) sent.push(typed);
      keys.keyup();
      keys.keyup();
    }
    expect(sent.join("")).toBe("echo hi");
  });

  it("leave real keys and composed words to xterm", () => {
    const keys = new PhoneKeys();
    // Enter and Backspace come with their own key codes (also from the screen keyboard).
    expect(keys.keydown({ keyCode: 13, isComposing: false }, "ls")).toBe(true);
    expect(keys.keydown({ keyCode: 8, isComposing: false }, "ls")).toBe(true);
    expect(keys.input("ls")).toBeNull();
    // A word being composed: xterm composes it, and sends it after the composition ends.
    keys.compositionStart();
    expect(keys.keydown({ keyCode: 229, isComposing: true }, "")).toBe(true);
    expect(keys.keydown(ime, "ki")).toBe(true);
    expect(keys.input("kin")).toBeNull();
    keys.sent();
    expect(keys.keydown(ime, "king")).toBe(false);
    expect(keys.input("kings")).toBe("s");
  });

  it("leave the text to xterm when the key went up before it came", () => {
    const keys = new PhoneKeys();
    expect(keys.keydown(ime, "")).toBe(false);
    keys.keyup();
    // xterm writes this one itself (its own input handling, the key being up).
    expect(keys.input("a")).toBeNull();
  });

  it("are read the way xterm reads them: added letters, a deleted one, or a changed word", () => {
    expect(typedBetween("ec", "ech")).toBe("h");
    expect(typedBetween("ech", "ec")).toBe("\x7f");
    expect(typedBetween("teh", "the")).toBe("the");
    expect(typedBetween("same", "same")).toBe("");
  });
});

describe("the height of the terminals", () => {
  it("stays between a usable minimum and three quarters of the thread", () => {
    expect(clampHeight(260, 800)).toBe(260);
    expect(clampHeight(20, 800)).toBe(140);
    expect(clampHeight(900, 800)).toBe(600);
    // A very low window still gets the minimum.
    expect(clampHeight(300, 100)).toBe(140);
  });
});
