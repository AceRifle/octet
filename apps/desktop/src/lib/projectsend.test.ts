// Pure rules and wording for copying a project from this PC to another computer.

import { describe, expect, it } from "vitest";

import {
  alreadyThereWords,
  besideChoices,
  besideProblem,
  besideTicked,
  COPY_BESIDE_OPEN,
  COPY_INSTEAD,
  COPY_ROW_DETAIL,
  COPY_TITLE,
  copyAbout,
  copyBesideNote,
  copyButton,
  copyLead,
  copyTravels,
  isThere,
  NOT_SENT,
  onlyHereAbout,
  onlyHereWords,
  orFetchTitle,
  parentOf,
  SEND_STOPPED,
  sendQueue,
  sendTitle,
  sentWords,
  skippedLine,
  takeId,
  thenWords,
  type CloneFlow,
} from "./projects";

describe("copy from this PC wording", () => {
  it("has the exact titles, lead, travel lines, and button wording", () => {
    expect(COPY_TITLE).toBe("Copy from this PC");
    expect(copyLead("Server")).toBe(
      "Octet sends the folder from this PC to Server through Connect. Nothing needs to be on GitHub.",
    );
    expect(NOT_SENT).toBe("Not sent: what a .gitignore names, such as build folders and keys.");
    expect(copyTravels({ root: "C:\\Users\\sam\\Projects\\octet" })).toEqual([
      "Its whole history, with every branch.",
      "Changes you have not committed, and files that were never committed, such as notes.",
      NOT_SENT,
    ]);
    expect(copyTravels({ root: null })).toEqual(["Every file in the folder.", NOT_SENT]);
    expect(copyTravels({ root: "   " })).toEqual(["Every file in the folder.", NOT_SENT]);
    expect(copyTravels(null)).toEqual(["Every file in the folder.", NOT_SENT]);

    expect(copyButton("octet", "Server", [])).toBe("Copy octet to Server");
    expect(copyButton("octet", "Server", ["project-notes"])).toBe("Copy octet and project-notes to Server");
    expect(copyButton("octet", "Server", ["project-notes", "shared-docs"])).toBe(
      "Copy octet and 2 folders beside it to Server",
    );
  });

  it("formats sendTitle for every phase and for a problem", () => {
    const base: CloneFlow = {
      machine: "d_server",
      name: "Server",
      address: "C:\\Users\\sam\\Projects\\octet",
      branch: null,
      id: null,
      path: null,
      said: [],
      done: null,
      problem: null,
      stopping: false,
      forDraft: true,
      send: {
        phase: "packing",
        folder: "C:\\Users\\sam\\Projects\\project-notes",
        sent: 0,
        size: 0,
        waiting: ["C:\\Users\\sam\\Projects\\octet"],
        project: "C:\\Users\\sam\\Projects\\octet",
      },
    };
    expect(sendTitle(base)).toBe("Getting project-notes ready to send");
    expect(sendTitle({ ...base, send: { ...base.send!, phase: "sending" } })).toBe("Sending project-notes to Server");
    expect(sendTitle({ ...base, send: { ...base.send!, phase: "unpacking" } })).toBe("Server is unpacking project-notes");
    expect(sendTitle({ ...base, problem: "Something went wrong." })).toBe("octet was not copied to Server");
  });

  it("formats sentWords under 1 MB, at/over 1 MB, and clamps sent to size", () => {
    expect(sentWords(256 * 1024, 512 * 1024)).toBe("256 of 512 KB");
    expect(sentWords(700 * 1024, 512 * 1024)).toBe("512 of 512 KB");
    expect(sentWords(0, 1024 * 1024)).toBe("0.0 of 1.0 MB");
    expect(sentWords(Math.round(12.4 * 1024 * 1024), Math.round(40.1 * 1024 * 1024))).toBe("12.4 of 40.1 MB");
    expect(sentWords(50 * 1024 * 1024, Math.round(40.1 * 1024 * 1024))).toBe("40.1 of 40.1 MB");
  });

  it("has exact skipped, already-there, beside-problem, and stopped sentences", () => {
    expect(skippedLine("project-notes", "Server")).toBe("project-notes is already on Server, so it was left as it is.");
    expect(alreadyThereWords("octet", "/home/sam/projects", "Server")).toBe(
      "octet is already in /home/sam/projects on Server. Choose that folder there, or rename it there first.",
    );
    expect(besideProblem("project-notes", "The folder is not there.")).toBe(
      "project-notes could not be copied: The folder is not there.",
    );
    expect(SEND_STOPPED).toBe("The copy was stopped, and nothing of it was kept.");
  });

  it("has exact screen constants, notes, banner lines, thenWords, and copyAbout", () => {
    expect(COPY_INSTEAD).toBe("Copy from this PC instead…");
    expect(COPY_BESIDE_OPEN).toBe("Also copy a folder beside it…");
    expect(copyBesideNote("octet", "Server")).toBe(
      "Each one lands beside octet on Server, so the two stay neighbours.",
    );
    expect(orFetchTitle("Server")).toBe("Or let Server fetch it from GitHub");
    expect(COPY_ROW_DETAIL).toBe("from this PC, as it is now");
    expect(onlyHereWords("octet")).toBe("octet is only on this PC (no Git remote yet).");
    expect(onlyHereAbout("Server")).toBe(" Copy it to Server as it is, or choose a folder there.");

    expect(thenWords([])).toBe("");
    expect(thenWords(["C:\\Users\\sam\\Projects\\octet"])).toBe("Then: octet");
    expect(
      thenWords([
        "C:\\Users\\sam\\Projects\\project-notes",
        "C:\\Users\\sam\\Projects\\shared-docs",
        "C:\\Users\\sam\\Projects\\octet",
      ]),
    ).toBe("Then: project-notes, shared-docs, octet");

    expect(copyAbout(true)).toBe(
      "Start a thread on a connected computer so it keeps working even when this PC is off.",
    );
    expect(copyAbout(false)).toBe(
      "Copy this project to a connected computer so it keeps working even when this PC is off, or connect a GitHub repository above.",
    );
  });
});

describe("copy from this PC rules", () => {
  it("checks whether a folder name is in a FolderList regardless of case", () => {
    expect(isThere("octet", null)).toBe(false);
    const list = { path: "/home/sam/projects", folders: [{ name: "Shop-Site", git: true }, { name: "notes" }] };
    expect(isThere("shop-site", list)).toBe(true);
    expect(isThere("NOTES", list)).toBe(true);
    expect(isThere("other", list)).toBe(false);
  });

  it("lists neighbouring folders with the right separator, excluding the project and dot-folders", () => {
    expect(besideChoices("C:\\Users\\sam\\Projects\\octet", null)).toEqual([]);
    expect(
      besideChoices("C:\\Users\\sam\\Projects\\Octet", {
        path: "C:\\Users\\sam\\Projects",
        folders: [
          { name: ".git" },
          { name: "alpha" },
          { name: "octet", git: true },
          { name: "project-notes", git: true },
          { name: ".cache" },
        ],
      }),
    ).toEqual([
      { name: "alpha", dir: "C:\\Users\\sam\\Projects\\alpha" },
      { name: "project-notes", dir: "C:\\Users\\sam\\Projects\\project-notes" },
    ]);

    expect(
      besideChoices("/home/sam/projects/octet", {
        path: "/home/sam/projects",
        folders: [
          { name: ".hidden" },
          { name: "octet" },
          { name: "project-notes" },
          { name: "shared" },
        ],
      }),
    ).toEqual([
      { name: "project-notes", dir: "/home/sam/projects/project-notes" },
      { name: "shared", dir: "/home/sam/projects/shared" },
    ]);
  });

  it("finds the parent folder for Windows, POSIX, and root paths", () => {
    expect(parentOf("C:\\Users\\sam\\Projects\\octet")).toBe("C:\\Users\\sam\\Projects");
    expect(parentOf("C:\\Users\\sam\\Projects\\octet\\")).toBe("C:\\Users\\sam\\Projects");
    expect(parentOf("C:\\Users")).toBe("C:\\");
    expect(parentOf("C:\\")).toBeNull();
    expect(parentOf("C:")).toBeNull();

    expect(parentOf("/home/sam/octet")).toBe("/home/sam");
    expect(parentOf("/home/sam/octet/")).toBe("/home/sam");
    expect(parentOf("/home")).toBe("/");
    expect(parentOf("/")).toBeNull();
    expect(parentOf("")).toBeNull();
  });

  it("generates a valid takeId matching the engine rule", () => {
    const id = takeId();
    expect(id).toMatch(/^tk[a-z0-9]{22}$/);
    expect(id).toMatch(/^[A-Za-z0-9_-]{1,64}$/);
    expect(takeId(() => 0)).toBe(`tk${"a".repeat(22)}`);
    expect(takeId(() => 0.999999)).toBe(`tk${"9".repeat(22)}`);
  });

  it("orders neighbours first without doubles or the project, then the project", () => {
    expect(
      sendQueue("C:\\Users\\sam\\Projects\\octet", [
        "C:\\Users\\sam\\Projects\\notes",
        "C:\\Users\\sam\\Projects\\OCTET",
        "C:\\Users\\sam\\Projects\\docs",
        "C:\\Users\\sam\\Projects\\notes\\",
      ]),
    ).toEqual([
      "C:\\Users\\sam\\Projects\\notes",
      "C:\\Users\\sam\\Projects\\docs",
      "C:\\Users\\sam\\Projects\\octet",
    ]);
  });

  it("matches remembered neighbours regardless of case, in choices order, dropping missing ones", () => {
    const choices = [
      { name: "alpha", dir: "C:\\Users\\sam\\Projects\\alpha" },
      { name: "Project-Notes", dir: "C:\\Users\\sam\\Projects\\Project-Notes" },
      { name: "shared", dir: "C:\\Users\\sam\\Projects\\shared" },
    ];
    expect(besideTicked([], choices)).toEqual([]);
    expect(besideTicked(["project-notes"], [])).toEqual([]);
    expect(besideTicked(["SHARED", "gone-folder", "project-notes"], choices)).toEqual([
      { name: "Project-Notes", dir: "C:\\Users\\sam\\Projects\\Project-Notes" },
      { name: "shared", dir: "C:\\Users\\sam\\Projects\\shared" },
    ]);
  });
});
