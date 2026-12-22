// The usage check as the page does it against the stand-in engine
// (capability `usage_check`): opening the card asks only when a reading is
// old; "Check now" asks at once, for every account or for one; the old
// readings stay on screen while it asks, and a failure changes nothing; a
// limit that reset since it was read is drawn as not known; an engine
// without the capability is never asked.

import { beforeEach, describe, expect, it, vi } from "vitest";

import type { Request } from "./types";

vi.setConfig({ testTimeout: 20_000 });

type Store = typeof import("./store");

const tick = (ms = 0) => new Promise<void>((resolve) => setTimeout(resolve, ms));

async function until(what: () => boolean, why: string): Promise<void> {
  for (let waited = 0; waited < 5000; waited += 20) {
    if (what()) return;
    await tick(20);
  }
  throw new Error(`Waited in vain: ${why}`);
}

interface Pretend {
  without: (name: string | null) => void;
  usageCheck: (ms: number | "fail" | "signed_out" | "no_answer") => string;
}
const pretend = () => (globalThis as unknown as { octetMock: Pretend }).octetMock;

/** Every request the page made. */
let asked: Request[];

async function open(without: string | null = null): Promise<Store> {
  vi.resetModules();
  await import("./mock");
  const bridge = await import("./bridge");
  const api = await bridge.backend();
  if (without !== null) pretend().without(without);
  pretend().usageCheck(60);
  const request = api.request.bind(api);
  api.request = (req, machine) => {
    asked.push(req);
    return request(req, machine);
  };
  const store = await import("./store");
  await store.start();
  await until(() => store.getState().phase === "ready", "the page never was ready");
  await until(() => store.getState().capabilities !== null && store.getState().accounts.length > 0, "the engine never said what it can do");
  return store;
}

const checks = () => asked.filter((req) => typeof req === "object" && "usage_check" in req);
const byId = (store: Store, id: string) => store.getState().accounts.find((account) => account.id === id)!;

beforeEach(() => {
  asked = [];
  vi.stubGlobal("location", { search: "" });
  vi.stubGlobal("window", {});
  vi.stubGlobal("document", { hidden: true, querySelector: () => null });
  vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => undefined, removeItem: () => undefined });
});

describe("opening the card", () => {
  it("asks every account when a reading is old, keeps the old readings while it asks, then shows the new ones", async () => {
    const store = await open();
    const card = await import("./usagecard");
    expect(store.can(store.getState(), card.USAGE_CHECK)).toBe(true);
    const before = byId(store, "a1");
    expect(card.opensAsking(store.getState().accounts)).toBe(true);

    store.checkUsageIfOld();
    expect(checks()).toEqual([{ usage_check: {} }]);
    // While it asks: the spinner, and the readings as they were.
    expect(store.usageChecking(store.getState())).toBe(true);
    expect(byId(store, "a1").usage).toEqual(before.usage);

    await until(() => !store.usageChecking(store.getState()), "the check never ended");
    const a1 = byId(store, "a1");
    expect(a1.usage_checked_at).not.toBe(before.usage_checked_at);
    expect(a1.usage[0]!.used_percent).toBe(before.usage[0]!.used_percent! + 2);
    // Never read before: a first reading.
    expect(byId(store, "a3").usage.map((window) => window.name)).toEqual(["5 hour", "weekly"]);
    // Work, read by a thread three hours ago, is a Claude Code subscription too: asked afresh, its limit that reset starts again.
    expect(card.isStale(byId(store, "a2").usage[1]!)).toBe(false);
    expect(card.oldestAge([byId(store, "a2")])).toBe("checked just now");
    // OpenRouter is a checkable API key: gets spend, leaves usage empty, and records usage_checked_at.
    const openrouter = byId(store, "a4");
    expect(openrouter.usage_checked_at).toBeDefined();
    expect(openrouter.usage).toEqual([]);
    expect(openrouter.spend).toEqual({ used: 12.5, limit: 50, remaining: 37.5, currency: "USD", period: "monthly" });
    const format = await import("./format");
    expect(format.spendSummary(openrouter.spend)).toBe("Used $12.50 / $50.00");
    // A non-checkable API key (Anthropic) is never asked, and stays Paid per use.
    expect(byId(store, "a5").usage_checked_at).toBeUndefined();
    expect(byId(store, "a5").spend).toBeUndefined();
    expect(card.cardBody(byId(store, "a5"))).toBe("paid-per-use");

    // Opened again at once: nothing is old, nothing is asked.
    expect(card.opensAsking(store.getState().accounts)).toBe(false);
    store.checkUsageIfOld();
    expect(checks()).toHaveLength(1);
    expect(card.headerAge(store.getState().accounts)).toBe("checked just now");
  });
});

describe("as the engine answers", () => {
  it("refuses a named account its program cannot be asked for, and an unknown one, at once", async () => {
    await open();
    const api = await (await import("./bridge")).backend();
    await expect(api.request({ usage_check: { account: "a5" } })).rejects.toThrow("Anthropic only reports its limits while a thread runs.");
    await expect(api.request({ usage_check: { account: "nobody" } })).rejects.toThrow("There is no such account.");
  });

  it("skips a paused account, by name or with every account, and offers no Check now for it", async () => {
    const store = await open();
    const card = await import("./usagecard");
    const api = await (await import("./bridge")).backend();
    await api.request({ account_pause: { account: "a2", paused: true } });
    await until(() => byId(store, "a2").paused, "the account was never set aside");
    const before = byId(store, "a2");
    const personal = byId(store, "a1");
    expect(card.canAsk(before)).toBe(false);
    expect(card.canAsk(personal)).toBe(true);

    await store.checkUsage("a2");
    expect(byId(store, "a2")).toEqual(before);
    await store.checkUsage();
    expect(byId(store, "a2").usage_checked_at).toBe(before.usage_checked_at);
    expect(byId(store, "a1").usage_checked_at).not.toBe(personal.usage_checked_at);
    // Its old reading no longer holds the header's age back.
    expect(card.headerAge(store.getState().accounts)).toBe("checked just now");
  });

  it("says nothing when a check is refused: no notice, the readings as they were", async () => {
    const store = await open();
    const before = store.getState().accounts;
    const toasts = store.getState().toasts;
    await store.checkUsage("a5");
    expect(checks().at(-1)).toEqual({ usage_check: { account: "a5" } });
    expect(store.getState().toasts).toEqual(toasts);
    expect(store.getState().accounts).toBe(before);
    expect(store.getState().usageChecks).toEqual([]);
  });
});

describe("Check now", () => {
  it("asks at once, once while one runs, and for one account on its card", async () => {
    const store = await open();
    const first = store.checkUsage();
    void store.checkUsage();
    expect(checks()).toHaveLength(1);
    await first;
    expect(store.getState().usageChecks).toEqual([]);

    const one = store.checkUsage("a3");
    expect(checks().at(-1)).toEqual({ usage_check: { account: "a3" } });
    expect(store.usageChecking(store.getState(), "a3")).toBe(true);
    expect(store.usageChecking(store.getState(), "a1")).toBe(false);
    expect(store.usageChecking(store.getState())).toBe(false);
    await one;
    expect(store.usageChecking(store.getState(), "a3")).toBe(false);
  });

  it("stops spinning on a failure and leaves the readings as they were", async () => {
    const store = await open();
    pretend().usageCheck("fail");
    const before = store.getState().accounts;
    await store.checkUsage();
    expect(checks()).toHaveLength(1);
    expect(store.getState().usageChecks).toEqual([]);
    expect(store.getState().accounts).toBe(before);
  });
});

describe("drawn", () => {
  it("lists the programs, ages, no reading, Paid per use and a stale limit", async () => {
    const store = await open();
    vi.stubGlobal("self", globalThis);
    const React = await import("react");
    const { renderToString } = await import("react-dom/server");
    const { UsageCardBody } = await import("../components/UsageCard");
    const html = renderToString(React.createElement(UsageCardBody, { onAll: () => undefined }));
    expect(html).toMatch(/class="usage-pop-title">Usage</);
    // The header's age: the oldest reading a check can renew (Work's, read by a thread 3 hours ago).
    expect(html).toMatch(/class="usage-age">checked 3h ago</);
    expect(html).toMatch(/aria-label="Check now"/);
    expect(html).toMatch(/Claude Code/);
    expect(html).toMatch(/>Personal</);
    expect(html).toMatch(/No reading yet/);
    expect(html).toMatch(/Paid per use/);
    expect(html).toMatch(/All usage/);
    // The Work account's weekly limit reset since a thread read it: "—", an empty bar, no countdown.
    expect(html).toMatch(/usage-row usage-row-stale"><span class="usage-name">weekly<\/span><span class="meter meter-empty"[^>]*><\/span><span class="usage-number">—<\/span><\/div>/);
    // A limit that holds has its exact reset time as its tooltip.
    expect(html).toMatch(/class="usage-row" title="Resets /);
    expect(store.getState().accounts.length).toBeGreaterThan(0);

    // After checking usage: OpenRouter renders its spend and Anthropic still shows Paid per use.
    await store.checkUsage();
    const after = renderToString(React.createElement(UsageCardBody, { onAll: () => undefined })).replace(
      /<!-- -->/g,
      "",
    );
    expect(after).toContain("Used $12.50 / $50.00");
    expect(after).toContain("resets monthly");
    expect(after).toMatch(/Paid per use/);
  });
});

describe("an engine without usage_check", () => {
  it("is never asked", async () => {
    const store = await open("usage_check");
    await until(() => !store.can(store.getState(), "usage_check") && store.getState().phase === "ready", "the capability never went");
    store.checkUsageIfOld();
    await store.checkUsage();
    expect(checks()).toEqual([]);
  });
});

describe("signed out and no answer", () => {
  it("marks the account signed out at once, then signs in again in place without adding an account", async () => {
    const store = await open();
    const before = byId(store, "a1");
    const countBefore = store.getState().accounts.length;

    pretend().usageCheck("signed_out");
    await store.checkUsage("a1");
    expect(byId(store, "a1").signed_out).toBe(true);
    expect(byId(store, "a1").usage).toEqual(before.usage);
    expect(byId(store, "a1").usage_checked_at).toBe(before.usage_checked_at);

    asked.length = 0;
    await store.signIn("claude", false, { again: "a1" });
    expect(store.getState().signIn?.problem).toBeNull();
    expect(store.getState().signIn).toMatchObject({ step: { provider: "claude" } });
    const starts = asked.filter((req): req is Extract<Request, { sign_in_start: unknown }> => typeof req === "object" && "sign_in_start" in req);
    expect(starts).toHaveLength(1);
    expect(starts[0]!.sign_in_start.again).toBe("a1");
    expect(starts[0]!.sign_in_start.account).toBeUndefined();

    await store.sendSignInCode("good");
    await until(() => store.getState().signIn === null, "the sign-in dialog never closed");
    expect(store.getState().accounts).toHaveLength(countBefore);
    expect(byId(store, "a1").id).toBe("a1");
    expect(byId(store, "a1").label).toBe(before.label);
    expect(byId(store, "a1").signed_out).not.toBe(true);
    expect(store.getState().toasts.at(-1)?.text).toBe(`Signed in again: Claude Code account "${before.label}".`);
  });

  it("sets usage_check_failed when a check gets no answer, and clears it on a normal check", async () => {
    const store = await open();
    pretend().usageCheck("no_answer");
    await store.checkUsage("a1");
    expect(byId(store, "a1").usage_check_failed).toBe(true);

    pretend().usageCheck(60);
    await store.checkUsage("a1");
    expect(byId(store, "a1").usage_check_failed).not.toBe(true);
  });

  it("sends no again field when the engine lacks sign_in_again", async () => {
    const store = await open("sign_in_again");
    // Wait for `without`'s 50 ms reconnect timer to fire and settle before starting a sign-in.
    await tick(100);
    await until(
      () => store.getState().phase === "ready" && !store.can(store.getState(), "sign_in_again"),
      "the capability never went",
    );
    asked.length = 0;
    await store.signIn("claude", false, { again: "a1" });
    expect(store.getState().signIn?.problem).toBeNull();
    expect(store.getState().signIn).toMatchObject({ step: { provider: "claude" } });
    const starts = asked.filter((req): req is Extract<Request, { sign_in_start: unknown }> => typeof req === "object" && "sign_in_start" in req);
    expect(starts).toHaveLength(1);
    expect(starts[0]!.sign_in_start.again).toBeUndefined();
    expect(store.getState().signIn?.again).toBeNull();
    store.cancelSignIn();
  });

  it("keeps again when Try again starts a failed sign-in anew, and does not add an account", async () => {
    const store = await open();
    const { sameSignIn } = await import("./signin");
    const countBefore = store.getState().accounts.length;

    asked.length = 0;
    await store.signIn("claude", false, { again: "a1" });
    expect(store.getState().signIn?.again).toBe("a1");

    // A rejected code (contains `#`, not `good`) ends the sign-in with a problem.
    await store.sendSignInCode("bad#code");
    await until(() => store.getState().signIn?.problem != null, "the sign-in problem never came");

    const failed = store.getState().signIn!;
    await store.signIn(failed.provider, failed.device, sameSignIn(failed));
    expect(store.getState().signIn?.problem).toBeNull();
    expect(store.getState().signIn?.again).toBe("a1");

    const starts = asked.filter((req): req is Extract<Request, { sign_in_start: unknown }> => typeof req === "object" && "sign_in_start" in req);
    expect(starts).toHaveLength(2);
    expect(starts[1]!.sign_in_start.again).toBe("a1");
    expect(starts[1]!.sign_in_start.account).toBeUndefined();

    await store.sendSignInCode("good");
    await until(() => store.getState().signIn === null, "the sign-in dialog never closed");
    expect(store.getState().accounts).toHaveLength(countBefore);
  });
});
