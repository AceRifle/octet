import { describe, expect, it } from "vitest";

import { ALL_COMMITTED, BUSY_REASON, gitActions, LOOKING, type GitFacts } from "./gitactions";

const READY: GitFacts = { busy: false, running: false, diff: { uncommitted: true }, problem: null, ownCopy: true };

const by = (facts: GitFacts) => Object.fromEntries(gitActions(facts).map((choice) => [choice.action, choice]));

describe("what can be done with a thread's changes", () => {
  it("is commit, push, pull request and, for its own copy, merge, in that order", () => {
    expect(gitActions(READY).map((choice) => choice.action)).toEqual(["commit", "push", "pull_request", "merge"]);
    expect(gitActions({ ...READY, ownCopy: false }).map((choice) => choice.action)).toEqual(["commit", "push", "pull_request"]);
  });

  it("has the pane's words and the card's menu words", () => {
    expect(gitActions(READY).map((choice) => [choice.label, choice.menuLabel])).toEqual([
      ["Commit", "Commit…"],
      ["Push", "Push"],
      ["Pull request", "Pull request…"],
      ["Merge into project", "Merge…"],
    ]);
    // What asks something first opens a small form; Push is done at once.
    expect(gitActions(READY).map((choice) => choice.asks)).toEqual([true, false, true, true]);
  });

  it("can all be done when the changes are known and the AI is not working", () => {
    for (const choice of gitActions(READY)) expect(choice.enabled).toBe(true);
    expect(by(READY).commit!.title).toBe("Save the changes as a commit");
    expect(by(READY).push!.title).toBe("Send the commits to the project's server");
  });

  it("waits for the AI, and says so", () => {
    for (const choice of gitActions({ ...READY, busy: true })) {
      expect(choice.enabled).toBe(false);
      expect(choice.title).toBe(BUSY_REASON);
    }
  });

  it("waits until what changed is known, and says why it cannot be", () => {
    for (const choice of gitActions({ ...READY, diff: null })) {
      expect(choice.enabled).toBe(false);
      expect(choice.title).toBe(LOOKING);
    }
    const problem = "The folder is not a git repository.";
    for (const choice of gitActions({ ...READY, diff: null, problem })) expect(choice.title).toBe(problem);
  });

  it("is not done twice at once", () => {
    for (const choice of gitActions({ ...READY, running: true })) expect(choice.enabled).toBe(false);
  });

  it("offers no commit when everything is committed, but still the rest", () => {
    const all = by({ ...READY, diff: { uncommitted: false } });
    expect(all.commit).toMatchObject({ enabled: false, title: ALL_COMMITTED });
    expect(all.push!.enabled).toBe(true);
    expect(all.pull_request!.enabled).toBe(true);
    expect(all.merge!.enabled).toBe(true);
  });
});
