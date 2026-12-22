import { describe, expect, it, vi } from "vitest";

import {
  addExtraDirList,
  folderLabel,
  mergedExtraDirs,
  removeExtraDirList,
  routeDroppedPaths,
} from "./extradirs";

describe("extra context folders helpers", () => {
  it("merges and deduplicates project and thread extra dirs while ignoring project_dir", () => {
    const projectDir = "C:\\Users\\sam\\Projects\\app";
    const projectExtra = {
      "c:\\users\\sam\\projects\\app\\": [
        "C:\\Users\\sam\\Docs",
        "C:\\Users\\sam\\Projects\\app",
        "C:\\Users\\sam\\Docs\\",
      ],
    };
    const threadExtra = [
      "c:\\users\\sam\\docs",
      "C:\\Users\\sam\\Specs",
      "C:\\Users\\sam\\Projects\\app\\",
    ];

    const merged = mergedExtraDirs(projectDir, projectExtra, threadExtra);
    expect(merged).toEqual([
      { path: "C:\\Users\\sam\\Docs", label: "Docs", scope: "project" },
      { path: "C:\\Users\\sam\\Specs", label: "Specs", scope: "thread" },
    ]);
  });

  it("adds and removes extra dirs without duplicating existing entries or project_dir", () => {
    const projectDir = "/work/app";
    const added = addExtraDirList(
      ["/work/docs"],
      ["/work/app", "/work/docs/", "/work/specs"],
      projectDir,
    );
    expect(added.next).toEqual(["/work/docs", "/work/specs"]);
    expect(added.added).toEqual(["/work/specs"]);

    const removed = removeExtraDirList(added.next, "/work/docs");
    expect(removed).toEqual(["/work/specs"]);
    expect(folderLabel("/work/specs/")).toBe("specs");
  });
});

describe("routeDroppedPaths", () => {
  it("attaches dropped files and links dropped folders to the active local thread", async () => {
    const attachFiles = vi.fn();
    const linkDirs = vi.fn().mockResolvedValue(["/work/docs"]);
    const toast = vi.fn();

    await routeDroppedPaths(["/work/readme.md", "/work/docs"], {
      classifyPaths: async () => ({ files: ["/work/readme.md"], dirs: ["/work/docs"] }),
      attachFiles,
      activeThreadId: "t1",
      remote: false,
      canExtraDirs: true,
      readOnlyOrArchived: false,
      linkDirs,
      toast,
    });

    expect(attachFiles).toHaveBeenCalledWith(["/work/readme.md"]);
    expect(linkDirs).toHaveBeenCalledWith("t1", ["/work/docs"]);
    expect(toast).toHaveBeenCalledWith("Added folder docs as extra context.");
  });

  it("shows a helpful toast when dropping folders onto a remote thread", async () => {
    const attachFiles = vi.fn();
    const linkDirs = vi.fn();
    const toast = vi.fn();

    await routeDroppedPaths(["/work/docs"], {
      classifyPaths: async () => ({ files: [], dirs: ["/work/docs"] }),
      attachFiles,
      activeThreadId: "t-remote",
      remote: true,
      canExtraDirs: true,
      readOnlyOrArchived: false,
      linkDirs,
      toast,
    });

    expect(attachFiles).not.toHaveBeenCalled();
    expect(linkDirs).not.toHaveBeenCalled();
    expect(toast).toHaveBeenCalledWith(
      "Folders from this computer cannot be linked to a thread on another computer.",
    );
  });

  it("falls back to attaching all paths as files when classifyPaths is unavailable", async () => {
    const attachFiles = vi.fn();
    const linkDirs = vi.fn();
    const toast = vi.fn();

    await routeDroppedPaths(["/work/a.txt", "/work/b.txt"], {
      classifyPaths: async () => {
        throw new Error("unsupported");
      },
      attachFiles,
      activeThreadId: "t1",
      remote: false,
      canExtraDirs: true,
      readOnlyOrArchived: false,
      linkDirs,
      toast,
    });

    expect(attachFiles).toHaveBeenCalledWith(["/work/a.txt", "/work/b.txt"]);
    expect(linkDirs).not.toHaveBeenCalled();
    expect(toast).not.toHaveBeenCalled();
  });
});
