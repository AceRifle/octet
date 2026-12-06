import { describe, expect, it } from "vitest";

import {
  addPending,
  attachmentKind,
  attachmentsOf,
  attachmentsProblem,
  base64Of,
  extensionOf,
  fileName,
  imageMime,
  MAX_ATTACHMENTS,
  MAX_IMAGE_BYTES,
  MAX_SAVED_BYTES,
  pastedName,
  pendingOf,
  savableProblem,
  TOO_MANY,
  type Pending,
} from "./attachments";
import { applyEvents, EMPTY } from "./transcript";

describe("what kind of file something is", () => {
  it("takes the name from a path with either kind of slash", () => {
    expect(fileName("C:\\Users\\sam\\Pictures\\shot.png")).toBe("shot.png");
    expect(fileName("/home/sam/notes/todo.md")).toBe("todo.md");
    expect(fileName("plain.txt")).toBe("plain.txt");
  });

  it("reads the extension in lower case, and none where there is none", () => {
    expect(extensionOf("C:\\a\\Photo.JPG")).toBe("jpg");
    expect(extensionOf("/a/archive.tar.gz")).toBe("gz");
    expect(extensionOf("/a/Makefile")).toBe("");
    expect(extensionOf("/a/.env")).toBe("");
    // A dot in a folder's name is not the file's extension.
    expect(extensionOf("C:\\my.folder\\readme")).toBe("");
  });

  it("calls png, jpg, jpeg, gif and webp pictures, whatever their case", () => {
    for (const name of ["a.png", "a.jpg", "a.JPEG", "a.gif", "a.WebP"]) expect(attachmentKind(name)).toBe("image");
  });

  it("calls everything else a file", () => {
    for (const name of ["a.svg", "a.pdf", "a.txt", "a.bmp", "a.png.txt", "png", "a"]) {
      expect(attachmentKind(name)).toBe("file");
    }
  });

  it("names the type a picture is shown as", () => {
    expect(imageMime("a.jpg")).toBe("image/jpeg");
    expect(imageMime("a.JPEG")).toBe("image/jpeg");
    expect(imageMime("a.png")).toBe("image/png");
  });

  it("describes a file by its path", () => {
    expect(pendingOf("C:\\a\\shot.png")).toEqual({ path: "C:\\a\\shot.png", name: "shot.png", kind: "image" });
    expect(pendingOf("/a/notes.md", 12)).toEqual({ path: "/a/notes.md", name: "notes.md", kind: "file", size: 12 });
  });
});

describe("the limits on what is attached", () => {
  const many = (count: number): Pending[] => Array.from({ length: count }, (_, index) => pendingOf(`/a/file-${index}.txt`));

  it("adds files, but none twice", () => {
    const first = addPending([], [pendingOf("/a/one.txt"), pendingOf("/a/two.txt")]);
    expect(first.list.map((entry) => entry.name)).toEqual(["one.txt", "two.txt"]);
    const second = addPending(first.list, [pendingOf("/a/two.txt"), pendingOf("/a/three.txt")]);
    expect(second.list.map((entry) => entry.name)).toEqual(["one.txt", "two.txt", "three.txt"]);
    expect(second.left).toBe(0);
  });

  it("stops at the most a message can have and says how many did not fit", () => {
    const { list, left } = addPending(many(MAX_ATTACHMENTS - 1), [pendingOf("/b/x.txt"), pendingOf("/b/y.txt"), pendingOf("/b/z.txt")]);
    expect(list).toHaveLength(MAX_ATTACHMENTS);
    expect(list[list.length - 1]!.path).toBe("/b/x.txt");
    expect(left).toBe(2);
  });

  it("leaves the list it was given untouched", () => {
    const before = many(2);
    addPending(before, [pendingOf("/b/x.txt")]);
    expect(before).toHaveLength(2);
  });

  it("has nothing to say about a list that can be sent", () => {
    expect(attachmentsProblem([])).toBeNull();
    expect(attachmentsProblem(many(MAX_ATTACHMENTS))).toBeNull();
    expect(attachmentsProblem([pendingOf("/a/p.png", MAX_IMAGE_BYTES)])).toBeNull();
    // A size the page does not know is the engine's to check.
    expect(attachmentsProblem([pendingOf("/a/p.png")])).toBeNull();
  });

  it("refuses more files than a message can have", () => {
    expect(attachmentsProblem(many(MAX_ATTACHMENTS + 1))).toBe(TOO_MANY);
    expect(TOO_MANY).toContain("20");
  });

  it("refuses a picture that is too large, by name", () => {
    const problem = attachmentsProblem([pendingOf("/a/small.png", 10), pendingOf("/a/huge.png", MAX_IMAGE_BYTES + 1)]);
    expect(problem).toContain("huge.png");
    expect(problem).toContain("10 MB");
  });

  it("does not hold other files to the picture limit", () => {
    expect(attachmentsProblem([pendingOf("/a/huge.pdf", MAX_IMAGE_BYTES * 3)])).toBeNull();
  });
});

describe("data that has no file of its own", () => {
  it("can be saved when it is a picture or one of the plain kinds", () => {
    for (const name of ["a.png", "a.JPG", "a.webp", "a.txt", "a.md", "a.pdf", "a.json", "a.csv", "a.log"]) {
      expect(savableProblem(name, 100)).toBeNull();
    }
  });

  it("is turned away otherwise, with the way that does work", () => {
    for (const name of ["a.exe", "a.zip", "folder", "a.svg"]) {
      expect(savableProblem(name, 100)).toContain("paperclip");
    }
  });

  it("is turned away when it is too large", () => {
    expect(savableProblem("a.png", MAX_SAVED_BYTES)).toBeNull();
    expect(savableProblem("a.png", MAX_SAVED_BYTES + 1)).toContain("10 MB");
  });

  it("gets a name with an extension from its type when it has none", () => {
    expect(pastedName("", "image/png")).toBe("pasted.png");
    expect(pastedName("  ", "image/jpeg")).toBe("pasted.jpg");
    expect(pastedName("image", "image/webp")).toBe("image.webp");
    expect(pastedName("shot.png", "image/png")).toBe("shot.png");
    expect(pastedName("report.pdf", "")).toBe("report.pdf");
    // A type nothing is known about: the name stays as it is, and is turned away later.
    expect(pastedName("", "application/x-thing")).toBe("pasted");
  });

  it("is taken out of a data address", () => {
    expect(base64Of("data:image/png;base64,AAAA")).toBe("AAAA");
    expect(base64Of("data:;base64,")).toBe("");
    expect(base64Of("data:text/plain,hello")).toBeNull();
    expect(base64Of("https://example.com/a.png")).toBeNull();
  });
});

describe("attachments as the engine sends them", () => {
  it("are kept as they are", () => {
    const list = [
      { path: "C:\\a\\shot.png", name: "shot.png", kind: "image" },
      { path: "C:\\a\\notes.md", name: "notes.md", kind: "file" },
    ];
    expect(attachmentsOf(list)).toEqual(list);
  });

  it("are none when an older engine sends nothing", () => {
    expect(attachmentsOf(undefined)).toEqual([]);
    expect(attachmentsOf(null)).toEqual([]);
    expect(attachmentsOf("x")).toEqual([]);
  });

  it("tolerate what is missing or unknown", () => {
    expect(attachmentsOf([{ path: "/a/x.bin", kind: "video" }, { name: "no path" }, null, 3])).toEqual([
      { path: "/a/x.bin", name: "x.bin", kind: "file" },
    ]);
  });

  it("are shown with the message they went with", () => {
    const attachments = [{ path: "/a/shot.png", name: "shot.png", kind: "image" as const }];
    const transcript = applyEvents(EMPTY, [
      { seq: 0, ts: "2026-11-16T10:00:00Z", kind: { type: "user_message", text: "Look at this", attachments } },
      { seq: 1, ts: "2026-11-16T10:00:01Z", kind: { type: "user_message", text: "And this" } },
    ]);
    expect(transcript.items[0]).toMatchObject({ type: "user", text: "Look at this", attachments });
    expect(transcript.items[1]).toMatchObject({ type: "user", text: "And this", attachments: [] });
  });
});
