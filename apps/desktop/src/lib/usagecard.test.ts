// The usage card, worked out without a page: what it lists and in which
// order, the age of a reading, whether opening it asks afresh, and which
// limits have reset since they were read.

import { describe, expect, it, vi } from "vitest";

import { usageSummary } from "./format";
import type { Account, ProviderCatalog } from "./types";
import {
  ageWords,
  ASK_AFTER_MS,
  askable,
  bodyWords,
  canAsk,
  cardBody,
  cardPrograms,
  checkFailed,
  headerAge,
  headerAgeAccounts,
  isStale,
  NO_READING,
  noAnswerWords,
  oldestAge,
  oldestReading,
  opensAsking,
  PAID_PER_USE,
  resetTooltip,
  SIGN_IN_AGAIN,
  SIGNED_OUT,
} from "./usagecard";

const NOW = Date.parse("2026-12-01T12:00:00Z");
const ago = (minutes: number) => new Date(NOW - minutes * 60_000).toISOString();
const ahead = (minutes: number) => new Date(NOW + minutes * 60_000).toISOString();

function account(id: string, provider: string, patch: Partial<Account> = {}): Account {
  return {
    id,
    provider,
    kind: "subscription",
    label: id,
    identity: null,
    usage: [],
    exhausted_until: null,
    paused: false,
    created_at: ago(1000),
    ...patch,
  };
}

const CATALOG = [
  { provider: "claude", name: "Claude Code", models: [] },
  { provider: "codex", name: "Codex", models: [] },
  { provider: "openrouter", name: "OpenRouter", models: [] },
] as ProviderCatalog[];

describe("the age of a reading", () => {
  it("is said as checked just now, or so many minutes, hours or days ago", () => {
    expect(ageWords(ago(0.2), NOW)).toBe("checked just now");
    expect(ageWords(ago(5), NOW)).toBe("checked 5m ago");
    expect(ageWords(ago(180), NOW)).toBe("checked 3h ago");
    expect(ageWords(ago(3 * 1440), NOW)).toBe("checked 3d ago");
  });

  it("is the oldest reading's among the accounts, and nothing without one", () => {
    const accounts = [account("a", "claude", { usage_checked_at: ago(2) }), account("b", "claude", { usage_checked_at: ago(40) }), account("c", "codex")];
    expect(oldestReading(accounts)).toBe(ago(40));
    expect(oldestAge(accounts, NOW)).toBe("checked 40m ago");
    expect(oldestAge([account("c", "codex")], NOW)).toBeNull();
    expect(oldestReading([account("x", "codex", { usage_checked_at: "not a time" })])).toBeNull();
  });

  it("in a header counts only the accounts a check can renew; none can be asked: every one shown", () => {
    const fresh = account("a", "claude", { usage_check: true, usage_checked_at: ago(0.5) });
    const threadOnly = account("w", "claude", { usage_checked_at: ago(180) });
    expect(headerAgeAccounts([fresh, threadOnly])).toEqual([fresh]);
    expect(headerAge([fresh, threadOnly], NOW)).toBe("checked just now");
    expect(headerAge([threadOnly], NOW)).toBe("checked 3h ago");
    // One that can be asked but was never read says nothing; nothing at all without a reading.
    expect(headerAge([account("c", "codex", { usage_check: true }), threadOnly], NOW)).toBeNull();
    expect(headerAge([], NOW)).toBeNull();
  });
});

describe("opening the card", () => {
  it("asks when a reading that can be renewed is older than five minutes or missing", () => {
    const fresh = account("a", "claude", { usage_check: true, usage_checked_at: ago(1) });
    expect(opensAsking([fresh], NOW)).toBe(false);
    expect(opensAsking([{ ...fresh, usage_checked_at: new Date(NOW - ASK_AFTER_MS + 1000).toISOString() }], NOW)).toBe(false);
    expect(opensAsking([{ ...fresh, usage_checked_at: ago(6) }], NOW)).toBe(true);
    expect(opensAsking([fresh, account("b", "codex", { usage_check: true })], NOW)).toBe(true);
  });

  it("offers Check now only for an account the engine says it can ask and that is not set aside", () => {
    const sub = account("a", "claude", { usage_check: true });
    expect(canAsk(sub)).toBe(true);
    expect(canAsk({ ...sub, paused: true })).toBe(false);
    expect(canAsk(account("k", "openrouter", { kind: "api_key" }))).toBe(false);
    expect(canAsk(account("g", "antigravity"))).toBe(false);
    // The card's own Check now is offered when any can be asked.
    expect(askable([{ ...sub, paused: true }, account("g", "antigravity")])).toEqual([]);
    expect(askable([sub, account("g", "antigravity")])).toEqual([sub]);
    // A paused account's old reading neither asks on opening nor holds the header's age back.
    const pausedOld = account("p", "codex", { usage_check: true, paused: true, usage_checked_at: ago(600) });
    const fresh = { ...sub, usage_checked_at: ago(1) };
    expect(opensAsking([fresh, pausedOld], NOW)).toBe(false);
    expect(headerAge([fresh, pausedOld], NOW)).toBe("checked 1m ago");
  });

  it("offers Check now for an Antigravity account once the engine says its program can be asked", () => {
    // Its program's help names its status line for one session (stage 12): the engine says usage_check.
    const agy = account("g", "antigravity", { usage_check: true, plan: "Google AI Pro" });
    expect(canAsk(agy)).toBe(true);
    expect(askable([agy, account("o", "antigravity")])).toEqual([agy]);
    expect(opensAsking([agy], NOW)).toBe(true);
    expect(canAsk({ ...agy, paused: true })).toBe(false);
  });

  it("does not ask for readings no check can renew", () => {
    // Old, or never read, but no check without a thread can ask for them.
    expect(opensAsking([account("a", "claude", { usage_checked_at: ago(600) }), account("k", "openrouter", { kind: "api_key" })], NOW)).toBe(false);
    expect(opensAsking([], NOW)).toBe(false);
  });
});

describe("a limit read before it reset", () => {
  it("is stale once its reset time has passed; one without a reset time never is", () => {
    expect(isStale({ name: "weekly", used_percent: 63, resets_at: ago(30) }, NOW)).toBe(true);
    expect(isStale({ name: "weekly", used_percent: 63, resets_at: ago(0) }, NOW)).toBe(true);
    expect(isStale({ name: "5 hour", used_percent: 42, resets_at: ahead(1) }, NOW)).toBe(false);
    expect(isStale({ name: "5 hour", used_percent: 42, resets_at: null }, NOW)).toBe(false);
  });

  it("has the exact reset time as the row's tooltip", () => {
    expect(resetTooltip(ahead(125))).toMatch(/^Resets \S/);
    expect(resetTooltip("not a time")).toBe("");
  });
});

describe("what the card lists", () => {
  it("lists each program with an account in the catalog's order, keys last, a label only when a program has several", () => {
    const accounts = [
      account("k", "openrouter", { kind: "api_key", label: "OpenRouter" }),
      account("x", "codex", { label: "ChatGPT" }),
      account("p", "claude", { label: "Personal", usage: [{ name: "5 hour", used_percent: 42, resets_at: ahead(60) }] }),
      account("w", "claude", { label: "Work" }),
      account("z", "zed", { label: "Zed" }),
    ];
    const programs = cardPrograms(accounts, CATALOG);
    expect(programs.map((program) => [program.provider, program.name])).toEqual([
      ["claude", "Claude Code"],
      ["codex", "Codex"],
      ["zed", "zed"],
      ["openrouter", "OpenRouter"],
    ]);
    expect(programs[0]!.accounts.map((entry) => [entry.account.id, entry.label, entry.body])).toEqual([
      ["p", "Personal", "limits"],
      ["w", "Work", "no-reading"],
    ]);
    expect(programs[1]!.accounts[0]!.label).toBeNull();
    expect(programs[3]!.accounts[0]!.body).toBe("paid-per-use");
  });

  it("shows a model's own weekly limit (Claude Code's Fable) as a row of its own, as the engine names it", async () => {
    const usage = [
      { name: "5 hour", used_percent: 42, resets_at: ahead(60) },
      { name: "weekly", used_percent: 7.5, resets_at: ahead(3 * 1440) },
      { name: "weekly (Fable)", used_percent: 55, resets_at: ahead(4 * 1440) },
      // Claude Code may give the share used as null: the row is still shown.
      { name: "weekly (Quill)", used_percent: null, resets_at: ahead(4 * 1440) },
    ];
    const claude = account("p", "claude", { usage, usage_check: true });
    const [program] = cardPrograms([claude], CATALOG);
    expect(program!.accounts.map((entry) => entry.body)).toEqual(["limits"]);
    expect(usageSummary(claude, NOW)).toBe("5 hour 58% left · weekly 93% left · weekly (Fable) 45% left · weekly (Quill)");
    vi.stubGlobal("self", globalThis);
    const React = await import("react");
    const { renderToString } = await import("react-dom/server");
    const { LimitMeters } = await import("../components/Limits");
    const shown = renderToString(React.createElement(LimitMeters, { account: claude, now: NOW }))
      .replace(/<!-- -->/g, "")
      .replace(/<[^>]+>/g, " ")
      .replace(/\s+/g, " ");
    expect(shown).toContain("weekly (Fable) 45%");
    expect(shown).toContain("weekly (Quill) —");
    expect(shown.indexOf("weekly 93%")).toBeLessThan(shown.indexOf("weekly (Fable)"));
  });

  it("shows Antigravity's four limits as rows, as the engine names them, in place of its plan", async () => {
    const usage = [
      { name: "5 hour", used_percent: 25, resets_at: ahead(180) },
      { name: "weekly", used_percent: 10, resets_at: ahead(5 * 1440) },
      { name: "5 hour (other models)", used_percent: 0, resets_at: null },
      { name: "weekly (other models)", used_percent: 50, resets_at: ahead(3 * 1440) },
    ];
    const agy = account("g", "antigravity", { usage, usage_check: true, plan: "Google AI Pro" });
    expect(cardBody(agy)).toBe("limits");
    expect(usageSummary(agy, NOW)).toBe(
      "5 hour 75% left · weekly 90% left · 5 hour (other models) 100% left · weekly (other models) 50% left",
    );
    vi.stubGlobal("self", globalThis);
    const React = await import("react");
    const { renderToString } = await import("react-dom/server");
    const { LimitMeters } = await import("../components/Limits");
    const shown = renderToString(React.createElement(LimitMeters, { account: agy, now: NOW }))
      .replace(/<!-- -->/g, "")
      .replace(/<[^>]+>/g, " ")
      .replace(/\s+/g, " ");
    for (const row of ["5 hour 75%", "weekly 90%", "5 hour (other models) 100%", "weekly (other models) 50%"]) expect(shown).toContain(row);
  });

  it("shows API-key spend in cardBody and LimitMeters, with a meter only when a limit is known", async () => {
    const withLimit = account("k1", "openrouter", {
      kind: "api_key",
      spend: { used: 12.5, limit: 50, remaining: 37.5, currency: "USD", period: "monthly" },
    });
    const usedOnly = account("k2", "openrouter", {
      kind: "api_key",
      spend: { used: 4.25, currency: "USD" },
    });
    const balanceOnly = account("k3", "moonshot-api", {
      kind: "api_key",
      spend: { remaining: 42.5, currency: "USD" },
    });
    expect(cardBody(withLimit)).toBe("limits");
    expect(cardBody(usedOnly)).toBe("limits");
    expect(cardBody(balanceOnly)).toBe("limits");
    expect(cardBody(account("k4", "openrouter", { kind: "api_key" }))).toBe("paid-per-use");
    expect(cardBody(account("k5", "openrouter", { kind: "api_key", spend: {} }))).toBe("paid-per-use");

    vi.stubGlobal("self", globalThis);
    const React = await import("react");
    const { renderToString } = await import("react-dom/server");
    const { LimitMeters } = await import("../components/Limits");

    const limitHtml = renderToString(React.createElement(LimitMeters, { account: withLimit, now: NOW })).replace(
      /<!-- -->/g,
      "",
    );
    expect(limitHtml).toContain("Used $12.50 / $50.00");
    expect(limitHtml).toContain('class="meter ');
    expect(limitHtml).toContain("75% left");
    expect(limitHtml).toContain("resets monthly");

    const usedOnlyHtml = renderToString(React.createElement(LimitMeters, { account: usedOnly, now: NOW }));
    expect(usedOnlyHtml).toContain("Used $4.25");
    expect(usedOnlyHtml).not.toContain('class="meter');

    const balanceOnlyHtml = renderToString(React.createElement(LimitMeters, { account: balanceOnly, now: NOW }));
    expect(balanceOnlyHtml).toContain("$42.50 left");
    expect(balanceOnlyHtml).not.toContain('class="meter');
  });

  it("colours Meter by remaining severity (high at <=10%, mid at <=30%, normal above)", async () => {
    vi.stubGlobal("self", globalThis);
    const React = await import("react");
    const { renderToString } = await import("react-dom/server");
    const { Meter } = await import("../components/ui");

    const zero = renderToString(React.createElement(Meter, { percent: 0 }));
    expect(zero).toContain("meter-high");
    expect(zero).toContain("width:0%");

    const low = renderToString(React.createElement(Meter, { percent: 10 }));
    expect(low).toContain("meter-high");

    const mid = renderToString(React.createElement(Meter, { percent: 25 }));
    expect(mid).toContain("meter-mid");
    expect(mid).not.toContain("meter-high");

    const plenty = renderToString(React.createElement(Meter, { percent: 80 }));
    expect(plenty).not.toContain("meter-mid");
    expect(plenty).not.toContain("meter-high");
  });

  it("says Paid per use for a key without a reading, and shows a key's limits when it has some", () => {
    expect(cardBody(account("k", "openrouter", { kind: "api_key" }))).toBe("paid-per-use");
    expect(cardBody(account("k", "openrouter", { kind: "api_key", usage: [{ name: "credits", used_percent: 10, resets_at: null }] }))).toBe("limits");
    expect(cardBody(account("c", "codex"))).toBe("no-reading");
  });

  it("names the plan of an account without limits in place of No reading yet", () => {
    const agy = account("g", "antigravity", { plan: "Google AI Pro" });
    expect(cardBody(agy)).toBe("plan");
    expect(bodyWords(agy, cardBody(agy))).toBe("Google AI Pro");
    // Limits, once there are some, are shown instead.
    const read = account("g", "antigravity", { plan: "Google AI Pro", usage: [{ name: "quota", used_percent: 100, resets_at: null }] });
    expect(cardBody(read)).toBe("limits");
    // A blank or missing plan says nothing new; a key stays paid per use.
    for (const plan of [undefined, null, "", "  "]) {
      const none = account("g", "antigravity", { plan });
      expect(cardBody(none)).toBe("no-reading");
      expect(bodyWords(none, cardBody(none))).toBe(NO_READING);
    }
    const key = account("k", "openrouter", { kind: "api_key", plan: "Pro" });
    expect(bodyWords(key, cardBody(key))).toBe(PAID_PER_USE);
    expect(bodyWords(account("c", "codex"), "no-reading")).toBe(NO_READING);
  });

  it("has plain words for signed out and no answer, and checkFailed only when usage_check_failed is not superseded", () => {
    expect(SIGNED_OUT).toBe("Signed out.");
    expect(SIGN_IN_AGAIN).toBe("Sign in again");
    expect(noAnswerWords(account("a", "claude"), "Claude Code")).toBe(
      "No answer from Claude Code just now. If this keeps happening, sign in again.",
    );
    expect(noAnswerWords(account("k", "openrouter", { kind: "api_key" }), "OpenRouter")).toBe(
      "No answer from the service just now.",
    );

    expect(checkFailed(account("a", "claude"))).toBe(false);
    expect(checkFailed(account("a", "claude", { usage_check_failed: false }))).toBe(false);
    expect(checkFailed(account("a", "claude", { usage_check_failed: true }))).toBe(true);
    expect(checkFailed(account("a", "claude", { usage_check_failed: true, signed_out: true }))).toBe(false);
    expect(checkFailed(account("a", "claude", { usage_check_failed: true, paused: true }))).toBe(false);
  });

  it("renders a signed-out notice with a Sign in again button only when signed_out is true", async () => {
    vi.stubGlobal("self", globalThis);
    const React = await import("react");
    const { renderToString } = await import("react-dom/server");
    const { SignedOutNotice } = await import("../components/UsageCard");

    const ok = renderToString(React.createElement(SignedOutNotice, { account: account("a", "claude") }));
    expect(ok).toBe("");

    const out = renderToString(React.createElement(SignedOutNotice, { account: account("a", "claude", { signed_out: true }) }));
    expect(out).toContain("Signed out.");
    expect(out).toContain("Sign in again");
  });

  it("renders a check-failed notice with a Sign in again button for a subscription, without a button for an API key, and never when signed out", async () => {
    vi.stubGlobal("self", globalThis);
    const React = await import("react");
    const { renderToString } = await import("react-dom/server");
    const { CheckFailedNotice } = await import("../components/UsageCard");

    const healthy = renderToString(React.createElement(CheckFailedNotice, { account: account("a", "claude"), program: "Claude Code" }));
    expect(healthy).toBe("");

    const sub = renderToString(
      React.createElement(CheckFailedNotice, {
        account: account("a", "claude", { usage_check_failed: true }),
        program: "Claude Code",
      }),
    );
    expect(sub).toContain("No answer from Claude Code just now. If this keeps happening, sign in again.");
    expect(sub).toContain("<button");
    expect(sub).toContain("Sign in again");

    const key = renderToString(
      React.createElement(CheckFailedNotice, {
        account: account("k", "openrouter", { kind: "api_key", usage_check_failed: true }),
        program: "OpenRouter",
      }),
    );
    expect(key).toContain("No answer from the service just now.");
    expect(key).not.toContain("<button");
    expect(key).not.toContain("Sign in again");

    const signedOut = renderToString(
      React.createElement(CheckFailedNotice, {
        account: account("a", "claude", { usage_check_failed: true, signed_out: true }),
        program: "Claude Code",
      }),
    );
    expect(signedOut).toBe("");
  });
});
