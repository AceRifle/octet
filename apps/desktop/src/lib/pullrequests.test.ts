import { describe, expect, it } from "vitest";

import {
  ASK_EVERY_MS,
  askAgainNow,
  branchTitle,
  BRANCH_SHOWN,
  cutMiddle,
  LOT,
  lots,
  prLabel,
  prNumber,
  prShown,
  prTitle,
  prTone,
  threadsOn,
  withThreadGit,
} from "./pullrequests";
import type { PullRequestInfo, PullRequestState, ThreadSnapshot } from "./types";

const pr = (state: PullRequestState, title = "Round the checkout total"): PullRequestInfo => ({
  number: 123,
  url: "https://github.com/sam/shop-site/pull/123",
  title,
  state,
});

const listed = (id: string, archived = false) => ({ meta: { id, archived } }) as unknown as ThreadSnapshot;

describe("the words of a pull request's mark", () => {
  it("names it by its number, its title and its state", () => {
    expect(prNumber(pr("open"))).toBe("#123");
    expect(prTitle(pr("open"))).toBe("Pull request #123: Round the checkout total — open");
    expect(prTitle(pr("draft"))).toBe("Pull request #123: Round the checkout total — draft");
    expect(prTitle(pr("merged"))).toBe("Pull request #123: Round the checkout total — merged");
    expect(prTitle(pr("closed"))).toBe("Pull request #123: Round the checkout total — closed");
    // A state this build does not know, and no title: what is known is said.
    expect(prTitle(pr("other", "  "))).toBe("Pull request #123");
    expect(prLabel(pr("open"))).toBe("Pull request #123: Round the checkout total — open. Opens it in the browser.");
  });

  it("says the state as a word in the header", () => {
    expect(prShown(pr("open"))).toBe("#123 Open");
    expect(prShown(pr("draft"))).toBe("#123 Draft");
    expect(prShown(pr("merged"))).toBe("#123 Merged");
    expect(prShown(pr("closed"))).toBe("#123 Closed");
    expect(prShown(pr("other"))).toBe("#123");
  });

  it("has the colour of its state, and a grey one for a state it does not know", () => {
    for (const state of ["open", "draft", "merged", "closed", "other"] as const) expect(prTone(pr(state))).toBe(state);
    expect(prTone(pr("queued" as PullRequestState))).toBe("other");
  });
});

describe("a branch in the header", () => {
  it("is cut in the middle when long, so both ends stay", () => {
    expect(cutMiddle("fix/invoices")).toBe("fix/invoices");
    const long = "feature/dark-theme-for-the-product-page-and-its-reviews";
    const shown = cutMiddle(long);
    expect([...shown]).toHaveLength(BRANCH_SHOWN);
    expect(shown.startsWith("feature/dark-t")).toBe(true);
    expect(shown.endsWith("d-its-reviews")).toBe(true);
    expect(shown).toContain("…");
    expect(cutMiddle("abcdefghij", 5)).toBe("ab…ij");
  });

  it("has its whole name in the title", () => {
    expect(branchTitle("fix/invoices", null, false)).toBe("This thread works on the branch fix/invoices");
    expect(branchTitle("octet/x", "~\\.octet\\worktrees\\t4", true)).toBe(
      "This thread works in its own copy, on the branch octet/x: ~\\.octet\\worktrees\\t4 — click to open the folder",
    );
    expect(branchTitle("octet/x", "/home/sam/.octet/worktrees/s1", false)).toBe(
      "This thread works in its own copy, on the branch octet/x: /home/sam/.octet/worktrees/s1",
    );
  });
});

describe("which threads are asked about", () => {
  it("asks in lots of at most a hundred", () => {
    const ids = Array.from({ length: 250 }, (_, index) => `t${index}`);
    const asked = lots(ids);
    expect(LOT).toBe(100);
    expect(asked.map((lot) => lot.length)).toEqual([100, 100, 50]);
    expect(asked.flat()).toEqual(ids);
    expect(lots([])).toEqual([]);
  });

  it("asks each computer about its own listed threads", () => {
    const threads = { a: listed("a"), b: listed("b"), c: listed("c", true), s: listed("s") };
    const home = { s: "server" };
    expect(threadsOn(threads, home, null)).toEqual(["a", "b"]);
    expect(threadsOn(threads, home, "server")).toEqual(["s"]);
    expect(threadsOn(threads, home, "laptop")).toEqual([]);
  });

  it("asks again every five minutes, only while the window can be seen", () => {
    expect(ASK_EVERY_MS).toBe(5 * 60 * 1000);
    const at = 1_000_000;
    expect(askAgainNow(at, at + ASK_EVERY_MS - 1, false)).toBe(false);
    expect(askAgainNow(at, at + ASK_EVERY_MS, false)).toBe(true);
    expect(askAgainNow(at, at + ASK_EVERY_MS * 3, true)).toBe(false);
  });

  it("keeps what was known of the others when some are told", () => {
    const known = { a: { thread: "a", branch: "main" }, b: { thread: "b", branch: "fix" } };
    const told = withThreadGit(known, [{ thread: "b", branch: "fix", pull_request: pr("merged") }]);
    expect(told.a).toBe(known.a);
    expect(told.b?.pull_request?.state).toBe("merged");
    expect(withThreadGit(known, [])).toBe(known);
  });
});
