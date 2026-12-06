import { describe, expect, it } from "vitest";

import { commentText, lineCount, parsePatch, reviewFiles, sideBySide } from "./diff";

const PATCH = `diff --git a/src/new.ts b/src/new.ts
new file mode 100644
index 0000000..3b18e51
--- /dev/null
+++ b/src/new.ts
@@ -0,0 +1,3 @@
+export const one = 1;
+
+export const two = 2;
diff --git a/src/cart/total.ts b/src/cart/total.ts
index 83db48f..bf2a1c3 100644
--- a/src/cart/total.ts
+++ b/src/cart/total.ts
@@ -1,4 +1,5 @@
 import { Line } from "./line";
+import { lineCents } from "./cents";

 export function total(lines: Line[]) {
-  let sum = 0;
+  let cents = 0;
@@ -20,4 +21,4 @@ export function total(lines: Line[]) {
   }
--- a comment that starts with two dashes
+++ a comment that starts with two pluses
   return sum;
 }
diff --git a/src/old.ts b/src/old.ts
deleted file mode 100644
index 9daeafb..0000000
--- a/src/old.ts
+++ /dev/null
@@ -1,2 +0,0 @@
-export const gone = true;
-export default gone;
\\ No newline at end of file
diff --git a/docs/read me.md b/docs/guide.md
similarity index 90%
rename from docs/read me.md
rename to docs/guide.md
index 1111111..2222222 100644
--- a/docs/read me.md
+++ b/docs/guide.md
@@ -3 +3 @@
-Old words
+New words
\\ No newline at end of file
diff --git a/logo.png b/logo.png
index 1234567..89abcde 100644
Binary files a/logo.png and b/logo.png differ
diff --git a/src/long.ts b/src/long.ts
index aaaaaaa..bbbbbbb 100644
--- a/src/long.ts
+++ b/src/long.ts
@@ -10,6 +10,8 @@ function long() {
 const a = 1;
+const b = 2;
 const c = 3;
`;

describe("parsePatch", () => {
  const files = parsePatch(PATCH);

  it("finds every file, its path and what happened to it", () => {
    expect(files.map((file) => [file.path, file.status])).toEqual([
      ["src/new.ts", "added"],
      ["src/cart/total.ts", "modified"],
      ["src/old.ts", "deleted"],
      ["docs/guide.md", "renamed"],
      ["logo.png", "modified"],
      ["src/long.ts", "modified"],
    ]);
    expect(files[3]!.oldPath).toBe("docs/read me.md");
    expect(files.map((file) => file.binary)).toEqual([false, false, false, false, true, false]);
  });

  it("counts added and removed lines", () => {
    expect(files.map((file) => [file.added, file.removed])).toEqual([
      [3, 0],
      [3, 2],
      [0, 2],
      [1, 1],
      [0, 0],
      [1, 0],
    ]);
    expect(lineCount(files[1]!)).toBe(11);
    expect(lineCount(files[4]!)).toBe(0);
  });

  it("numbers the lines of an added file from one", () => {
    const [hunk] = files[0]!.hunks;
    expect(hunk!.lines.map((line) => [line.kind, line.oldLine, line.newLine, line.text])).toEqual([
      ["added", null, 1, "export const one = 1;"],
      ["added", null, 2, ""],
      ["added", null, 3, "export const two = 2;"],
    ]);
  });

  it("numbers both sides through two blocks of changes", () => {
    const [first, second] = files[1]!.hunks;
    expect(files[1]!.hunks).toHaveLength(2);
    expect(first!.lines.map((line) => [line.kind, line.oldLine, line.newLine])).toEqual([
      ["context", 1, 1],
      ["added", null, 2],
      ["context", 2, 3],
      ["context", 3, 4],
      ["removed", 4, null],
      ["added", null, 5],
    ]);
    expect([second!.oldStart, second!.oldCount, second!.newStart, second!.newCount]).toEqual([20, 4, 21, 4]);
    expect(second!.section).toBe("export function total(lines: Line[]) {");
    // Lines that look like the start of a file are still lines of the block.
    expect(second!.lines.map((line) => [line.kind, line.oldLine, line.newLine, line.text])).toEqual([
      ["context", 20, 21, "  }"],
      ["removed", 21, null, "-- a comment that starts with two dashes"],
      ["added", null, 22, "++ a comment that starts with two pluses"],
      ["context", 22, 23, "  return sum;"],
      ["context", 23, 24, "}"],
    ]);
    expect(files[1]!.truncated).toBe(false);
  });

  it("numbers the lines of a deleted file and notes a missing last line break", () => {
    const lines = files[2]!.hunks[0]!.lines;
    expect(lines.map((line) => [line.kind, line.oldLine, line.newLine])).toEqual([
      ["removed", 1, null],
      ["removed", 2, null],
    ]);
    expect(lines.map((line) => line.noNewline === true)).toEqual([false, true]);
  });

  it("reads a block whose line counts are left out, and the marker at the very end", () => {
    const lines = files[3]!.hunks[0]!.lines;
    expect(lines.map((line) => [line.kind, line.oldLine, line.newLine, line.noNewline === true])).toEqual([
      ["removed", 3, null, false],
      ["added", null, 3, true],
    ]);
  });

  it("marks the file a patch was cut short in, and keeps what it could read", () => {
    const cut = files[5]!;
    expect(cut.truncated).toBe(true);
    expect(cut.hunks[0]!.lines).toHaveLength(3);
    expect(files.slice(0, 5).some((file) => file.truncated)).toBe(false);
  });

  it("marks the last file when the engine says the patch was cut, wherever the cut fell", () => {
    const whole = PATCH.slice(0, PATCH.indexOf("diff --git a/src/old.ts"));
    expect(parsePatch(whole).some((file) => file.truncated)).toBe(false);
    expect(parsePatch(whole, true).map((file) => file.truncated)).toEqual([false, true]);
    // Cut in the middle of a line, and in the lines before a file's first block.
    const midLine = parsePatch(PATCH.slice(0, PATCH.indexOf("export const two")), true);
    expect(midLine).toHaveLength(1);
    expect(midLine[0]!.truncated).toBe(true);
    const midHeader = parsePatch(PATCH.slice(0, PATCH.indexOf("index 83db48f")), true);
    expect(midHeader.map((file) => [file.path, file.truncated, file.hunks.length])).toEqual([
      ["src/new.ts", false, 1],
      ["src/cart/total.ts", true, 0],
    ]);
  });

  it("has nothing to say about nothing, and skips what it does not know", () => {
    expect(parsePatch("")).toEqual([]);
    expect(parsePatch("warning: something\n\nnot a patch at all\n")).toEqual([]);
  });

  it("reads Windows line endings as part of the lines, not of the layout", () => {
    const [file] = parsePatch("diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-one\r\n+two\r\n");
    expect(file!.hunks[0]!.lines.map((line) => line.kind)).toEqual(["removed", "added"]);
  });

  it("reads a renamed file with nothing changed inside, and an empty new file", () => {
    const [moved, empty] = parsePatch(
      "diff --git a/a.txt b/b.txt\nsimilarity index 100%\nrename from a.txt\nrename to b.txt\n" +
        "diff --git a/empty.txt b/empty.txt\nnew file mode 100644\nindex 0000000..e69de29\n",
    );
    expect([moved!.path, moved!.oldPath, moved!.status, moved!.hunks.length]).toEqual(["b.txt", "a.txt", "renamed", 0]);
    expect([empty!.path, empty!.status, empty!.hunks.length]).toEqual(["empty.txt", "added", 0]);
  });

  it("reads paths git put in quotes", () => {
    const [file] = parsePatch(
      'diff --git "a/caf\\303\\251 menu.txt" "b/caf\\303\\251 menu.txt"\n--- "a/caf\\303\\251 menu.txt"\n+++ "b/caf\\303\\251 menu.txt"\n@@ -1 +1 @@\n-a\n+b\n',
    );
    expect(file!.path).toBe("café menu.txt");
  });

  it("reads a plain patch without git's first lines", () => {
    const plain = parsePatch("--- a/one.txt\n+++ b/one.txt\n@@ -1 +1 @@\n-a\n+b\n--- a/two.txt\n+++ b/two.txt\n@@ -1 +1,2 @@\n a\n+b\n");
    expect(plain.map((file) => [file.path, file.added, file.removed])).toEqual([
      ["one.txt", 1, 1],
      ["two.txt", 1, 0],
    ]);
  });
});

describe("sideBySide", () => {
  it("puts a removed line next to the line that replaced it", () => {
    const hunk = parsePatch(PATCH)[1]!.hunks[0]!;
    expect(sideBySide(hunk).map((row) => [row.left?.oldLine ?? null, row.right?.newLine ?? null])).toEqual([
      [1, 1],
      [null, 2],
      [2, 3],
      [3, 4],
      [4, 5],
    ]);
  });

  it("leaves the other side empty when lines were only added or only removed", () => {
    const added = parsePatch(PATCH)[0]!.hunks[0]!;
    expect(sideBySide(added).every((row) => row.left === null && row.right !== null)).toBe(true);
    const removed = parsePatch(PATCH)[2]!.hunks[0]!;
    expect(sideBySide(removed).every((row) => row.left !== null && row.right === null)).toBe(true);
  });
});

describe("commentText", () => {
  it("names the file and line the way the message box takes it", () => {
    expect(commentText("src/cart/total.ts", 14, "  round here too ")).toBe("`src/cart/total.ts:14` — round here too");
  });
});

describe("reviewFiles", () => {
  it("keeps the engine's list and order, and gives each file its changes", () => {
    const files = reviewFiles({
      files: [
        { path: "src/old.ts", status: "deleted" },
        { path: "docs/guide.md", status: "renamed" },
        { path: "src/never-sent.ts", status: "added" },
      ],
      patch: PATCH,
      truncated: true,
    });
    expect(files.slice(0, 3).map((file) => [file.path, file.status, file.oldPath, file.diff?.removed ?? null])).toEqual([
      ["src/old.ts", "deleted", null, 2],
      ["docs/guide.md", "renamed", "docs/read me.md", 1],
      // Listed, but its changes were beyond where the patch was cut.
      ["src/never-sent.ts", "added", null, null],
    ]);
    // Files only the patch knows follow.
    expect(files.slice(3).map((file) => file.path)).toEqual(["src/new.ts", "src/cart/total.ts", "logo.png", "src/long.ts"]);
  });

  it("copes with an answer that has nothing in it", () => {
    expect(reviewFiles({})).toEqual([]);
    expect(reviewFiles({ files: [], patch: "" })).toEqual([]);
  });
});
