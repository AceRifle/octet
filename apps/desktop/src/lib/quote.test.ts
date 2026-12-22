import { describe, expect, it } from "vitest";

import { formatQuote } from "./quote";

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
