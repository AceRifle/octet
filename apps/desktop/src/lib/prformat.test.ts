import { describe, expect, it } from "vitest";

import { failedRunIds, failingChecks, formatPrCommentsForChat } from "./prformat";
import type { PrCheck, PrComment } from "./types";

describe("failingChecks and failedRunIds", () => {
  const checks: PrCheck[] = [
    {
      name: "lint",
      state: "FAILURE",
      bucket: "fail",
      link: "https://github.com/org/repo/actions/runs/11111/job/1",
      workflow: "CI",
      run_id: "11111",
    },
    {
      name: "test-linux",
      state: "FAILURE",
      bucket: "fail",
      link: "https://github.com/org/repo/actions/runs/11111/job/2",
      workflow: "CI",
      run_id: "11111",
    },
    {
      name: "build-win",
      state: "FAILURE",
      bucket: "fail",
      link: "https://github.com/org/repo/actions/runs/22222/job/9",
      workflow: "Release",
      run_id: "22222",
    },
    {
      name: "external-ci",
      state: "FAILURE",
      bucket: "fail",
      link: "https://ci.example.com/build/55",
      workflow: null,
      run_id: null,
    },
    {
      name: "typecheck",
      state: "SUCCESS",
      bucket: "pass",
      link: "https://github.com/org/repo/actions/runs/33333/job/1",
      workflow: "CI",
      run_id: "33333",
    },
    {
      name: "deploy-preview",
      state: "PENDING",
      bucket: "pending",
      link: null,
      workflow: null,
      run_id: null,
    },
  ];

  it("filters to failing checks only", () => {
    expect(failingChecks(checks).map((c) => c.name)).toEqual([
      "lint",
      "test-linux",
      "build-win",
      "external-ci",
    ]);
  });

  it("deduplicates numeric run_ids from failing checks", () => {
    expect(failedRunIds(checks)).toEqual(["11111", "22222"]);
  });

  it("ignores non-numeric run_ids", () => {
    const dirty: PrCheck[] = [
      {
        name: "bad",
        state: "FAILURE",
        bucket: "fail",
        link: null,
        workflow: null,
        run_id: "--all",
      },
      {
        name: "good",
        state: "FAILURE",
        bucket: "fail",
        link: null,
        workflow: null,
        run_id: "98765",
      },
    ];
    expect(failedRunIds(dirty)).toEqual(["98765"]);
  });
});

describe("formatPrCommentsForChat", () => {
  it("returns empty string for empty list", () => {
    expect(formatPrCommentsForChat(42, [])).toBe("");
  });

  it("formats inline and general comments cleanly with file:line, author, and quoted body", () => {
    const comments: PrComment[] = [
      {
        id: "c1",
        author: "alice",
        body: "Please handle the empty case.\n\nSee the helper above.",
        path: "src/lib/parser.rs",
        line: 84,
        created_at: "2026-12-15T10:00:00Z",
        url: "https://github.com/org/repo/pull/42#discussion_r1",
      },
      {
        id: "c2",
        author: "bob",
        body: "Looks good overall, just one nit.",
        path: null,
        line: null,
        created_at: "2026-12-15T10:05:00Z",
        url: "https://github.com/org/repo/pull/42#issuecomment-2",
      },
    ];

    const formatted = formatPrCommentsForChat(42, comments);
    expect(formatted).toContain("PR #42");
    expect(formatted).toContain("@alice");
    expect(formatted).toContain("src/lib/parser.rs:84");
    expect(formatted).toContain("> Please handle the empty case.");
    expect(formatted).toContain("> See the helper above.");
    expect(formatted).toContain("@bob");
    expect(formatted).toContain("> Looks good overall, just one nit.");
    expect(formatted.endsWith("\n\n")).toBe(true);
  });

  it("omits line number when path is present without line", () => {
    const comments: PrComment[] = [
      {
        id: "c3",
        author: "carol",
        body: "File-level note",
        path: "README.md",
        line: null,
        created_at: null,
        url: null,
      },
    ];
    const formatted = formatPrCommentsForChat(7, comments);
    expect(formatted).toContain("README.md");
    expect(formatted).not.toContain("README.md:");
    expect(formatted).toContain("> File-level note");
  });
});
