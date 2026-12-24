import { describe, expect, it } from "vitest";

import { lineCount, pastedChipLabel, pastedFileName } from "./paste";

describe("paste line count formatting", () => {
  it("counts lines accurately for empty, single-line, and multi-line text", () => {
    expect(lineCount("")).toBe(0);
    expect(lineCount("hello")).toBe(1);
    expect(lineCount("a\nb\nc")).toBe(3);
    expect(lineCount("a\r\nb\r\n")).toBe(3);
  });

  it("formats large pasted text chip labels with line counts", () => {
    const name = pastedFileName(1);
    expect(pastedChipLabel(name, 412)).toBe("pasted-1.txt (412 lines)");
    expect(pastedChipLabel(name, 1)).toBe("pasted-1.txt (1 line)");
    expect(pastedChipLabel(name)).toBe("pasted-1.txt");
    expect(pastedChipLabel(name, 0)).toBe("pasted-1.txt");
  });
});
