import { describe, expect, it } from "vitest";

import { formatQuote, isInsideThinking, rangeTouchesThinking } from "./quote";

describe("formatQuote", () => {
  it("returns empty string for empty or whitespace-only input", () => {
    expect(formatQuote("")).toBe("");
    expect(formatQuote("   ")).toBe("");
    expect(formatQuote("\r\n\t \n")).toBe("");
  });

  it("prefixes a single line and appends a blank line", () => {
    expect(formatQuote("hello world")).toBe("> hello world\n\n");
  });

  it("normalizes CRLF and trims leading and trailing blank lines", () => {
    expect(formatQuote("\r\n  \r\nfirst line\r\nsecond line\r\n\r\n  ")).toBe("> first line\n> second line\n\n");
  });

  it("turns empty inner lines into bare > markers", () => {
    expect(formatQuote("paragraph one\n\n   \nparagraph two")).toBe("> paragraph one\n>\n>\n> paragraph two\n\n");
  });
});

describe("thinking quote guard", () => {
  const makeEl = (insideThinking: boolean) => ({
    closest: (selector: string) =>
      insideThinking && (selector.includes(".thinking-text") || selector.includes("[data-thinking='true']"))
        ? ({} as Element)
        : null,
  });

  it("detects elements and text nodes inside thinking blocks", () => {
    const thinkingEl = makeEl(true);
    const normalEl = makeEl(false);
    expect(isInsideThinking(null)).toBe(false);
    expect(isInsideThinking(thinkingEl)).toBe(true);
    expect(isInsideThinking(normalEl)).toBe(false);
    expect(isInsideThinking({ parentElement: thinkingEl })).toBe(true);
    expect(isInsideThinking({ parentElement: normalEl })).toBe(false);
  });

  it("blocks ranges starting, ending, or intersecting thinking blocks while allowing normal ranges", () => {
    const thinkingEl = makeEl(true);
    const normalEl = makeEl(false);
    const thinkingNode = {} as Node;

    expect(
      rangeTouchesThinking({
        startContainer: { parentElement: thinkingEl },
        endContainer: { parentElement: normalEl },
        commonAncestorContainer: normalEl,
        intersectsNode: () => false,
      }),
    ).toBe(true);

    expect(
      rangeTouchesThinking({
        startContainer: { parentElement: normalEl },
        endContainer: { parentElement: thinkingEl },
        commonAncestorContainer: normalEl,
        intersectsNode: () => false,
      }),
    ).toBe(true);

    expect(
      rangeTouchesThinking(
        {
          startContainer: { parentElement: normalEl },
          endContainer: { parentElement: normalEl },
          commonAncestorContainer: normalEl,
          intersectsNode: (node) => node === thinkingNode,
        },
        { querySelectorAll: () => [thinkingNode] },
      ),
    ).toBe(true);

    expect(
      rangeTouchesThinking(
        {
          startContainer: { parentElement: normalEl },
          endContainer: { parentElement: normalEl },
          commonAncestorContainer: normalEl,
          intersectsNode: () => false,
        },
        { querySelectorAll: () => [thinkingNode] },
      ),
    ).toBe(false);
  });
});
