// Carrying on by itself, the rules without a screen: the words of the card,
// the countdown, which mark a thread's row gets, Octet's own message in the
// conversation, and the words of the two settings.

import { describe, expect, it } from "vitest";

import {
  autoContinueOf,
  BY_OCTET,
  clockWords,
  countdownEvery,
  countdownWords,
  failureTitle,
  longestOf,
  LONGEST_CHOICES,
  MOST_TRIES,
  notWaiting,
  rowMark,
  rowWords,
  THREAD_SIGN_IN,
  threadNeedsSignIn,
  triesWords,
  waitCard,
  waitingOf,
  waitOn,
  whenWords,
} from "./carryon";
import { itemWords } from "./shared";
import { applyEvents, EMPTY } from "./transcript";
import type { Account, ThreadMeta, Waiting } from "./types";

/** 24 November 2026, 13:53 in this computer's time. */
const NOW = new Date(2026, 10, 24, 13, 53, 0).getTime();
const at = (day: number, hour: number, minute: number, second = 0) => new Date(2026, 10, day, hour, minute, second).toISOString();
const wait = (more: Partial<Waiting> = {}): Waiting => ({
  reason: "limit",
  until: at(24, 14, 5),
  since: at(24, 13, 10),
  attempt: 1,
  message: "Octet will carry on by itself at 14:05, when the limit of “Work” resets.",
  ...more,
});

describe("the time a thread carries on", () => {
  it("is said as a clock time, with the day when it is not today", () => {
    expect(clockWords(at(24, 14, 5), NOW)).toBe("14:05");
    expect(clockWords(at(24, 9, 0), NOW)).toBe("09:00");
    expect(clockWords(at(25, 9, 10), NOW)).toBe("tomorrow 09:10");
    expect(clockWords(at(27, 14, 5), NOW)).toBe("27 Nov 14:05");
    expect(clockWords(new Date(2027, 0, 2, 8, 0).toISOString(), NOW)).toBe("2 Jan 2027 08:00");
    expect(clockWords("not a time", NOW)).toBe("");
  });

  it("counts down in seconds, minutes and hours, and stops once it has come", () => {
    expect(countdownWords(new Date(NOW + 45_000).toISOString(), NOW)).toBe("in 45 seconds");
    expect(countdownWords(new Date(NOW + 1_000).toISOString(), NOW)).toBe("in 1 second");
    expect(countdownWords(new Date(NOW + 400).toISOString(), NOW)).toBe("in 1 second");
    expect(countdownWords(new Date(NOW + 60_000).toISOString(), NOW)).toBe("in 1 minute");
    expect(countdownWords(at(24, 14, 5), NOW)).toBe("in 12 minutes");
    expect(countdownWords(new Date(NOW + 11.6 * 60_000).toISOString(), NOW)).toBe("in 12 minutes");
    expect(countdownWords(new Date(NOW + 60 * 60_000).toISOString(), NOW)).toBe("in 1 hour");
    expect(countdownWords(new Date(NOW + 125 * 60_000).toISOString(), NOW)).toBe("in 2 hours 5 minutes");
    expect(countdownWords(new Date(NOW + 61 * 60_000).toISOString(), NOW)).toBe("in 1 hour 1 minute");
    expect(countdownWords(new Date(NOW).toISOString(), NOW)).toBeNull();
    expect(countdownWords(at(24, 13, 0), NOW)).toBeNull();
    expect(countdownWords("not a time", NOW)).toBeNull();
  });

  it("moves on every second near the end, else every fifteen, and not at all without a time", () => {
    expect(countdownEvery(new Date(NOW + 90_000).toISOString(), NOW)).toBe(1000);
    expect(countdownEvery(new Date(NOW - 5_000).toISOString(), NOW)).toBe(1000);
    expect(countdownEvery(at(24, 14, 5), NOW)).toBe(15_000);
    expect(countdownEvery(null, NOW)).toBeNull();
    expect(countdownEvery(undefined, NOW)).toBeNull();
  });
});

describe("the card at the end of a waiting thread", () => {
  it("says the engine's sentence, when, and no try on the first", () => {
    expect(waitCard(wait(), NOW)).toEqual({
      title: "Waiting for the limit to reset",
      text: "Octet will carry on by itself at 14:05, when the limit of “Work” resets.",
      when: "In 12 minutes, at 14:05",
      tries: null,
    });
  });

  it("counts the tries from the second on, never past the last", () => {
    expect(triesWords(1)).toBeNull();
    expect(triesWords(2)).toBe("Try 2 of 4");
    expect(triesWords(4)).toBe(`Try 4 of ${MOST_TRIES}`);
    expect(triesWords(9)).toBe("Try 4 of 4");
    expect(triesWords(undefined)).toBeNull();
    expect(waitCard(wait({ reason: "overloaded", attempt: 2, until: new Date(NOW + 60_000).toISOString() }), NOW)).toMatchObject({
      title: "Waiting for the service",
      when: "In 1 minute, at 13:54",
      tries: "Try 2 of 4",
    });
  });

  it("waits for the connection without a time, and says when the moment has come", () => {
    const offline = wait({ reason: "offline", until: null, message: "Octet cannot reach Claude Code. It will carry on when the connection is back." });
    expect(waitCard(offline, NOW)).toEqual({
      title: "Waiting for the connection",
      text: "Octet cannot reach Claude Code. It will carry on when the connection is back.",
      when: "Waiting for the connection",
      tries: null,
    });
    expect(whenWords({ until: undefined }, NOW)).toBe("Waiting for the connection");
    expect(whenWords({ until: at(24, 13, 50) }, NOW)).toBe("Any moment now");
  });

  it("has a sentence of its own when the engine gave none", () => {
    expect(waitCard(wait({ message: "  " }), NOW).text).toBe("Octet will carry on by itself when the limit resets.");
    expect(waitCard(wait({ reason: "overloaded", message: "" }), NOW).text).toBe("The service is busy. Octet will try again by itself.");
    expect(waitCard(wait({ reason: "offline", message: "" }), NOW).text).toBe(
      "Octet cannot reach the service. It will carry on when the connection is back.",
    );
  });

  it("is shown only from an engine that can carry on by itself, and not for an archived thread", () => {
    const meta = { waiting: wait(), archived: false };
    expect(waitingOf(meta, true)).toEqual(wait());
    expect(waitingOf(meta, false)).toBeNull();
    expect(waitingOf({ ...meta, archived: true }, true)).toBeNull();
    expect(waitingOf({ waiting: null, archived: false }, true)).toBeNull();
    expect(waitingOf({ archived: false }, true)).toBeNull();
  });

  it("handles auto_continue defaulting to true and updates copy when unchecked", () => {
    expect(autoContinueOf(wait())).toBe(true);
    expect(autoContinueOf(wait({ auto_continue: true }))).toBe(true);
    expect(autoContinueOf(wait({ auto_continue: false }))).toBe(false);

    const pausedFuture = wait({ auto_continue: false });
    expect(waitCard(pausedFuture, NOW)).toEqual({
      title: "Waiting for the limit to reset",
      text: "The limit resets at 14:05. Octet will not continue automatically.",
      when: "In 12 minutes, at 14:05",
      tries: null,
    });
    expect(rowWords(pausedFuture, NOW)).toBe("waiting until 14:05");

    const pausedPast = wait({ auto_continue: false, until: at(24, 13, 50) });
    expect(waitCard(pausedPast, NOW)).toEqual({
      title: "Waiting for the limit to reset",
      text: "Octet will not continue automatically. Send a message or press Continue now when you are ready.",
      when: "Limit reset — ready when you are",
      tries: null,
    });
    expect(rowWords(pausedPast, NOW)).toBe("limit reset");

    const pausedBusy = wait({ reason: "overloaded", auto_continue: false, until: at(24, 13, 50) });
    expect(waitCard(pausedBusy, NOW)).toMatchObject({
      title: "Waiting for the service",
      text: "The service was busy. Octet will not try again automatically.",
      when: "Ready when you are",
    });
    expect(rowWords(pausedBusy, NOW)).toBe("ready to continue");
  });
});

describe("a waiting thread in the lists", () => {
  it("says until when, or that it waits for the connection", () => {
    expect(rowWords(wait(), NOW)).toBe("waiting until 14:05");
    expect(rowWords(wait({ until: at(25, 9, 10) }), NOW)).toBe("waiting until tomorrow 09:10");
    expect(rowWords(wait({ until: null }), NOW)).toBe("waiting for the connection");
  });

  it("gets a quiet mark, never the look of a failure, and gives way to work and questions", () => {
    const waiting = wait();
    expect(rowMark({ status: "error" }, waiting, true)).toBe("waiting");
    expect(rowMark({ status: "idle" }, waiting, false)).toBe("waiting");
    expect(rowMark({ status: "running" }, waiting, false)).toBe("running");
    expect(rowMark({ status: "waiting_approval" }, waiting, false)).toBe("asks");
    expect(rowMark({ status: "error" }, null, true)).toBe("failed");
    expect(rowMark({ status: "idle" }, null, true)).toBe("unread");
    expect(rowMark({ status: "idle" }, null, false)).toBeNull();
  });

  it("is not one to look at, while its engine says it waits", () => {
    const meta = (id: string, waiting: Waiting | null): { meta: Pick<ThreadMeta, "id" | "waiting" | "archived"> } => ({
      meta: { id, waiting, archived: false },
    });
    const list = [meta("a", wait()), meta("b", null), meta("c", wait())];
    expect(notWaiting(list, () => true).map((entry) => entry.meta.id)).toEqual(["b"]);
    // (An engine that cannot say: nothing is left out.)
    expect(notWaiting(list, (id) => id !== "c").map((entry) => entry.meta.id)).toEqual(["b", "c"]);
  });
});

describe("what a failed turn and Octet's own message read as", () => {
  it("names a busy service and a lost connection, and leaves a limit to its own sentence", () => {
    expect(failureTitle("overloaded")).toBe("The service is busy");
    expect(failureTitle("offline")).toBe("The service could not be reached");
    expect(failureTitle("limit")).toBeNull();
    expect(failureTitle("auth")).toBeNull();
    expect(failureTitle("other")).toBeNull();
  });

  it("marks Octet's own message as Octet's, and only that one", () => {
    const shown = applyEvents(EMPTY, [
      { seq: 0, ts: at(24, 13, 0), kind: { type: "user_message", text: "Fix the rounding." } },
      { seq: 1, ts: at(24, 14, 5), kind: { type: "user_message", text: "Carry on from where you stopped.", by_octet: true } },
      { seq: 2, ts: at(24, 14, 5), kind: { type: "error", message: "API Error: 529 Overloaded", kind: "overloaded", lasting: false } },
    ]);
    const [mine, octets, failed] = shown.items;
    expect(mine).toMatchObject({ type: "user", text: "Fix the rounding." });
    expect(mine && "byOctet" in mine).toBe(false);
    expect(octets).toMatchObject({ type: "user", text: "Carry on from where you stopped.", byOctet: true });
    expect(failed).toMatchObject({ type: "error", kind: "overloaded" });
    expect(BY_OCTET).toBe("Octet · carried on by itself");
  });
});

describe("the two settings", () => {
  it("are on and a day when the engine never wrote them", () => {
    expect(waitOn(null)).toBe(true);
    expect(waitOn({})).toBe(true);
    expect(waitOn({ wait_for_reset: false })).toBe(false);
    expect(longestOf(null)).toBe("one_day");
    expect(longestOf({ longest_wait: "six_hours" })).toBe("six_hours");
    expect(longestOf({ longest_wait: "no_limit" })).toBe("no_limit");
    expect(longestOf({ longest_wait: "a_week" as never })).toBe("one_day");
    expect(LONGEST_CHOICES.map((choice) => choice.label)).toEqual(["6 hours", "24 hours", "No limit"]);
  });

  it("have words of their own among what the computers share", () => {
    expect(itemWords({ kind: "setting", name: "wait_for_reset" })).toBe(
      "the switch “Carry on by itself after a limit or a lost connection”",
    );
    expect(itemWords({ kind: "setting", name: "longest_wait" })).toBe("the setting “Longest wait”");
  });
});

describe("signing in again from inside a thread", () => {
  const claudeAccount = (more: Partial<Account> = {}): Account => ({
    id: "acc-claude",
    provider: "claude",
    kind: "subscription",
    label: "Work",
    identity: "me@example.com (max)",
    usage: [],
    exhausted_until: null,
    paused: false,
    created_at: at(24, 10, 0),
    base_url: null,
    signed_out: false,
    ...more,
  });

  const threadMeta = (more: Partial<ThreadMeta> = {}): Pick<ThreadMeta, "archived" | "waiting" | "account" | "target"> => ({
    archived: false,
    waiting: null,
    account: "acc-claude",
    target: { provider: "claude", model: "claude-opus-5-5" },
    ...more,
  });

  it("formats signed_out wait cards and row words cleanly", () => {
    const signedOutWait = wait({
      reason: "signed_out",
      until: null,
      attempt: 0,
      message: "Signed out of Claude Code (Work). Sign in again to carry on.",
    });
    expect(waitCard(signedOutWait, NOW)).toEqual({
      title: "Signed out",
      text: "Signed out of Claude Code (Work). Sign in again to carry on.",
      when: "Waiting for sign-in",
      tries: null,
    });
    expect(rowWords(signedOutWait, NOW)).toBe("signed out");
  });

  it("detects when a thread needs sign-in from waiting.signed_out or account.signed_out", () => {
    const caps = [THREAD_SIGN_IN, "sign_in_again"];
    const signedOutWait = wait({
      reason: "signed_out",
      until: null,
      attempt: 0,
      message: "Signed out of Claude Code (Work). Sign in again to carry on.",
    });

    // Waiting with signed_out
    expect(threadNeedsSignIn(threadMeta({ waiting: signedOutWait }), [claudeAccount()], caps)).toEqual({
      accountId: "acc-claude",
      provider: "claude",
      label: "Work",
      waiting: signedOutWait,
    });

    // Account flagged signed_out from usage check (no waiting yet)
    expect(threadNeedsSignIn(threadMeta(), [claudeAccount({ signed_out: true })], caps)).toEqual({
      accountId: "acc-claude",
      provider: "claude",
      label: "Work",
      waiting: null,
    });

    // Archived thread -> null
    expect(threadNeedsSignIn(threadMeta({ archived: true, waiting: signedOutWait }), [claudeAccount({ signed_out: true })], caps)).toBeNull();

    // Signed-in account and no signed_out wait -> null
    expect(threadNeedsSignIn(threadMeta(), [claudeAccount()], caps)).toBeNull();

    // Older engine without capability -> null
    expect(threadNeedsSignIn(threadMeta({ waiting: signedOutWait }), [claudeAccount({ signed_out: true })], [])).toBeNull();
  });
});
