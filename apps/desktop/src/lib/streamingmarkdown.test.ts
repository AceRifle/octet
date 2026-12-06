import { describe, expect, it } from "vitest";

import { splitStreamingMarkdown } from "./streamingmarkdown";

describe("splitStreamingMarkdown", () => {
  it("keeps short replies as one unsplit tail", () => {
    const text = "First paragraph.\n\nSecond paragraph.";
    expect(splitStreamingMarkdown(text)).toEqual({ stable: [], tail: text });
  });

  it("splits completed top-level paragraphs and keeps prefixes stable as tokens stream", () => {
    const p1 = "Paragraph one explains the change in detail.";
    const p2 = "Paragraph two walks through verification.";
    const step1 = `${p1}\n\n${p2}\n\nStreaming third`;
    const step2 = `${step1} paragraph with more words`;

    const first = splitStreamingMarkdown(step1, 10);
    const second = splitStreamingMarkdown(step2, 10);

    expect(first.stable).toEqual([p1, p2]);
    expect(first.tail).toBe("Streaming third");
    expect(second.stable).toEqual(first.stable);
    expect(second.tail).toBe("Streaming third paragraph with more words");
  });

  it("never splits inside an open or closed fenced code block containing blank lines", () => {
    const code = "```ts\nfunction a() {\n\n  return 1;\n}\n```";
    const open = "```ts\nfunction b() {\n\n  return 2;";
    const text = `Intro paragraph.\n\n${code}\n\n${open}`;
    const result = splitStreamingMarkdown(text, 10);
    expect(result.stable).toEqual(["Intro paragraph.", code]);
    expect(result.tail).toBe(open);
  });

  it("handles longer fences enclosing shorter backtick fences", () => {
    const nested = "````md\n```ts\nconst x = 1;\n```\n\nmore inside\n````";
    const text = `${nested}\n\nAfter nested fence.`;
    const result = splitStreamingMarkdown(text, 10);
    expect(result.stable).toEqual([nested]);
    expect(result.tail).toBe("After nested fence.");
  });

  it("keeps loose ordered lists together so numbering does not reset", () => {
    const list = "1. First item\n\n2. Second item\n\n3. Third item";
    const text = `Overview.\n\n${list}\n\nClosing note.`;
    const result = splitStreamingMarkdown(text, 10);
    expect(result.stable).toEqual(["Overview.", list]);
    expect(result.tail).toBe("Closing note.");
  });

  it("does not split documents with reference link definitions", () => {
    const text = "See [docs][1].\n\nMore explanation.\n\n[1]: https://example.com";
    expect(splitStreamingMarkdown(text, 10)).toEqual({ stable: [], tail: text });
  });
});
