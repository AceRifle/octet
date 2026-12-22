import { describe, expect, it } from "vitest";
import { projectItems } from "./menu";
import { projectMenu } from "./projectpages";
import {
  canMoveThread,
  canRelocateProject,
  otherProjectsForThread,
  PROJECT_RELOCATE,
} from "./projectrelocate";
import { threadMenu, type ThreadFacts } from "./threadmenu";
import type { ProjectInfo, ThreadSnapshot } from "./types";

function makeThread(overrides: Partial<ThreadSnapshot["meta"]> = {}): ThreadSnapshot {
  return {
    meta: {
      id: "t1",
      title: "Test thread",
      project_dir: "/work/alpha",
      target: { provider: "claude", model: "sonnet" },
      account: "acc1",
      permission: "ask",
      status: "idle",
      archived: false,
      parent: null,
      profile: null,
      agent: null,
      read_only: false,
      created_at: "2026-01-01T00:00:00Z",
      updated_at: "2026-01-01T00:00:00Z",
      ...overrides,
    },
    queue: [],
    usage: null,
  };
}

describe("projectrelocate helpers", () => {
  it("exports the project_relocate capability name", () => {
    expect(PROJECT_RELOCATE).toBe("project_relocate");
  });

  it("allows moving an idle normal thread when engine has capability", () => {
    expect(canMoveThread(makeThread(), true)).toBe(true);
  });

  it("hides move when engine lacks project_relocate capability", () => {
    expect(canMoveThread(makeThread(), false)).toBe(false);
  });

  it("hides move for threads with a git worktree copy", () => {
    const wt = makeThread({
      workspace: {
        path: "/octet/worktrees/t1",
        branch: "octet/t1",
        base: "abc123",
        root: "/work/alpha",
        repo: "/work/alpha",
      },
    });
    expect(canMoveThread(wt, true)).toBe(false);
  });

  it("hides move for busy, archived, sub-agent, and side-question threads", () => {
    expect(canMoveThread(makeThread({ status: "running" }), true)).toBe(false);
    expect(canMoveThread(makeThread({ status: "waiting_approval" }), true)).toBe(false);
    expect(canMoveThread(makeThread({ archived: true }), true)).toBe(false);
    expect(canMoveThread(makeThread({ parent: "parent-1" }), true)).toBe(false);
    expect(canMoveThread(makeThread({ side_of: "parent-1" }), true)).toBe(false);
  });

  it("allows moving a no-project thread into a project", () => {
    expect(canMoveThread(makeThread({ no_project: true }), true)).toBe(true);
  });

  it("gates project relocation on capability and idle status", () => {
    expect(canRelocateProject(true, false)).toBe(true);
    expect(canRelocateProject(false, false)).toBe(false);
    expect(canRelocateProject(true, true)).toBe(false);
  });

  it("filters out the thread's current project from move targets", () => {
    const projects: ProjectInfo[] = [
      { dir: "/work/alpha", name: "Alpha", pinned: false, exists: true },
      { dir: "/work/beta", name: "Beta", pinned: false, exists: true },
      { dir: "/work/gamma", name: null, pinned: true, exists: true },
    ];
    const normal = makeThread({ project_dir: "/work/alpha" });
    expect(otherProjectsForThread(projects, normal).map((p) => p.dir)).toEqual([
      "/work/beta",
      "/work/gamma",
    ]);

    const noProj = makeThread({ project_dir: "/octet/chats/t1", no_project: true });
    expect(otherProjectsForThread(projects, noProj).map((p) => p.dir)).toEqual([
      "/work/alpha",
      "/work/beta",
      "/work/gamma",
    ]);
  });

  it("includes Move to project… in threadMenu only when canMove is true", () => {
    const base: ThreadFacts = {
      archived: false,
      topLevel: true,
      pinned: false,
      busy: false,
      change: true,
      copyRead: false,
      opens: true,
      atComputer: true,
      saving: false,
      canContinue: false,
      clears: true,
      noProject: false,
      pullRequest: false,
      branch: false,
      deletes: true,
    };
    const withMove = threadMenu({ ...base, canMove: true });
    expect(withMove.some((e) => e.id === "move-project" && e.label === "Move to project…")).toBe(true);

    const withoutMove = threadMenu({ ...base, canMove: false });
    expect(withoutMove.some((e) => e.id === "move-project")).toBe(false);
  });

  it("places Point to moved folder… first when a project folder is missing", () => {
    const missingItems = projectItems(
      { project: "/work/gone", machine: null, starts: true, noProject: false, pages: true, change: true, missing: true, relocate: true },
      true,
    );
    expect(missingItems[0]?.id).toBe("relocate-project");
    expect(missingItems[0]?.label).toBe("Point to moved folder…");

    const missingMenu = projectMenu({ exists: false, starts: true, opens: true, change: true, relocate: true }, "Win32");
    expect(missingMenu[0]?.id).toBe("relocate-project");
  });
});
