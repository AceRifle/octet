import { describe, expect, it } from "vitest";

import {
  apiGroups,
  isUnknownCommand,
  isUntried,
  keyFormProblem,
  keyFormValues,
  subscriptionGroups,
} from "./accounts";
import {
  accountSummary,
  formatMoney,
  isProgramsChoice,
  isStale,
  joinPath,
  modelChoiceName,
  remainingPercent,
  spendSummary,
  targetLabel,
  usageSummary,
} from "./format";
import type { Account, ApiProviderInfo, ProviderCatalog, ProviderInfo } from "./types";

const providers: ProviderInfo[] = [
  { id: "claude", name: "Claude Code", several_accounts: true },
  { id: "cursor", name: "Cursor", several_accounts: false, untried: true },
  { id: "codex", name: "Codex", several_accounts: true },
  { id: "antigravity", name: "Antigravity", several_accounts: false },
  { id: "grok", name: "Grok", several_accounts: false, untried: true },
];

const services: ApiProviderInfo[] = [
  { id: "anthropic", name: "Anthropic", needs_base_url: false },
  { id: "compatible", name: "Another compatible service", needs_base_url: true },
];

function account(id: string, provider: string, more: Partial<Account> = {}): Account {
  return {
    id,
    provider,
    kind: "subscription",
    label: id,
    identity: null,
    usage: [],
    exhausted_until: null,
    paused: false,
    created_at: "2026-01-01T00:00:00Z",
    ...more,
  };
}

describe("subscriptionGroups", () => {
  it("puts the tried programs first, in the order given, and the untried ones behind", () => {
    const groups = subscriptionGroups(providers, []);
    expect(groups.main.map((entry) => entry.provider.id)).toEqual(["claude", "codex", "antigravity"]);
    expect(groups.more.map((entry) => entry.provider.id)).toEqual(["cursor", "grok"]);
    expect(groups.moreInUse).toBe(false);
  });

  it("shows the untried programs once one of them has an account", () => {
    const groups = subscriptionGroups(providers, [account("a", "claude"), account("b", "grok")]);
    expect(groups.moreInUse).toBe(true);
    expect(groups.more[1]!.accounts.map((entry) => entry.id)).toEqual(["b"]);
  });

  it("knows when a program takes no further sign-in", () => {
    const groups = subscriptionGroups(providers, [account("a", "claude"), account("b", "antigravity")]);
    const full = Object.fromEntries(groups.main.map((entry) => [entry.provider.id, entry.full]));
    expect(full).toEqual({ claude: false, codex: false, antigravity: true });
  });

  it("keeps API keys out of the subscriptions", () => {
    const groups = subscriptionGroups(providers, [account("k", "claude", { kind: "api_key" })]);
    expect(groups.main[0]!.accounts).toEqual([]);
  });

  it("treats a program from before `untried` as tried", () => {
    const old = [{ id: "claude", name: "Claude Code", several_accounts: true }];
    expect(subscriptionGroups(old, []).more).toEqual([]);
    expect(isUntried(old, "claude")).toBe(false);
    expect(isUntried(undefined, "claude")).toBe(false);
    expect(isUntried(providers, "grok")).toBe(true);
  });
});

describe("apiGroups", () => {
  it("lists every service with its keys only", () => {
    const groups = apiGroups(services, [
      account("k1", "anthropic", { kind: "api_key" }),
      account("s1", "anthropic"),
      account("k2", "compatible", { kind: "api_key", base_url: "https://example.com/v1" }),
    ]);
    expect(groups.map((entry) => [entry.provider.id, entry.accounts.map((key) => key.id), entry.canAdd])).toEqual([
      ["anthropic", ["k1"], true],
      ["compatible", ["k2"], true],
    ]);
  });

  it("is empty for a program that offers no services and has no keys", () => {
    expect(apiGroups([], [account("s1", "claude")])).toEqual([]);
  });

  it("keeps a key of a service the program does not list, once, under the catalog's name", () => {
    const catalog: ProviderCatalog[] = [{ provider: "newco", name: "NewCo", models: [] }];
    const keys = [account("k1", "newco", { kind: "api_key" }), account("k2", "newco", { kind: "api_key" })];
    const groups = apiGroups(services, keys, catalog);
    expect(groups).toHaveLength(3);
    expect(groups[2]).toMatchObject({ provider: { id: "newco", name: "NewCo" }, canAdd: false });
    expect(groups[2]!.accounts.map((key) => key.id)).toEqual(["k1", "k2"]);
  });
});

describe("the form for a key", () => {
  const good = { label: "Anthropic", key: "sk-12345678", baseUrl: "" };

  it("accepts a name and a key", () => {
    expect(keyFormProblem(good, false)).toBeNull();
  });

  it("asks for what is missing, one thing at a time", () => {
    expect(keyFormProblem({ ...good, label: "  " }, false)).toBe("Give the key a name.");
    expect(keyFormProblem({ ...good, key: " " }, false)).toBe("Paste the key.");
    expect(keyFormProblem(good, true)).toBe("Enter the service's address.");
  });

  it("wants a web address where an address is needed", () => {
    expect(keyFormProblem({ ...good, baseUrl: "example.com/v1" }, true)).toMatch(/https:\/\//);
    expect(keyFormProblem({ ...good, baseUrl: "https://" }, true)).toMatch(/https:\/\//);
    expect(keyFormProblem({ ...good, baseUrl: "https://my server/v1" }, true)).toMatch(/https:\/\//);
    expect(keyFormProblem({ ...good, baseUrl: " https://example.com/v1 " }, true)).toBeNull();
    expect(keyFormProblem({ ...good, baseUrl: "http://localhost:11434/v1" }, true)).toBeNull();
  });

  it("does not look at the address where none is needed", () => {
    expect(keyFormProblem({ ...good, baseUrl: "nonsense" }, false)).toBeNull();
    expect(keyFormValues({ ...good, baseUrl: "nonsense" }, false).baseUrl).toBeNull();
  });

  it("hands on tidied values", () => {
    expect(keyFormValues({ label: " Work ", key: " sk-12345678\n", baseUrl: " https://example.com/v1 " }, true)).toEqual({
      label: "Work",
      key: "sk-12345678",
      baseUrl: "https://example.com/v1",
    });
  });
});

describe("isUnknownCommand", () => {
  it("recognises a program that does not know the command", () => {
    expect(isUnknownCommand(new Error("Command add_api_account not found"))).toBe(true);
    expect(isUnknownCommand("Command open_path not found")).toBe(true);
  });

  it("leaves the program's own sentences alone", () => {
    expect(isUnknownCommand(new Error("The service did not accept this key."))).toBe(false);
    expect(isUnknownCommand(new Error("C:\\x\\y.txt was not found on this computer."))).toBe(false);
    expect(isUnknownCommand(new Error("The command line program was not found."))).toBe(false);
  });
});

describe("joinPath", () => {
  it("writes the file the way the folder is written", () => {
    expect(joinPath("C:\\Users\\sam\\shop", "src/cart/total.ts")).toBe("C:\\Users\\sam\\shop\\src\\cart\\total.ts");
    expect(joinPath("/home/sam/shop", "src/cart/total.ts")).toBe("/home/sam/shop/src/cart/total.ts");
  });

  it("does not double the separator", () => {
    expect(joinPath("C:\\Users\\sam\\shop\\", "/docs/a.md")).toBe("C:\\Users\\sam\\shop\\docs\\a.md");
    expect(joinPath("/home/sam/", "a.md")).toBe("/home/sam/a.md");
  });
});

describe("a program that chooses the model itself", () => {
  const cursor: ProviderCatalog = {
    provider: "cursor",
    name: "Cursor",
    models: [{ id: "default", name: "Default", description: "", efforts: [], default_effort: null, options: [], is_default: true }],
  };
  const two: ProviderCatalog = {
    provider: "codex",
    name: "Codex",
    models: [
      { id: "default", name: "Default", description: "", efforts: [], default_effort: null, options: [], is_default: true },
      { id: "sol", name: "6.1 Sol", description: "", efforts: [], default_effort: null, options: [], is_default: false },
    ],
  };

  it("is recognised only when Default is all there is", () => {
    expect(isProgramsChoice(cursor, "default")).toBe(true);
    expect(isProgramsChoice(two, "default")).toBe(false);
    expect(isProgramsChoice(undefined, "default")).toBe(false);
  });

  it("is named so that it reads well", () => {
    expect(modelChoiceName(cursor, cursor.models[0]!)).toBe("Default — the program's own choice");
    expect(modelChoiceName(two, two.models[0]!)).toBe("Default");
    expect(targetLabel([cursor, two], { provider: "cursor", model: "default" })).toBe("Cursor · default");
    expect(targetLabel([cursor, two], { provider: "codex", model: "sol", effort: "high" })).toBe("6.1 Sol · high");
  });
});

describe("accountSummary", () => {
  const now = Date.parse("2026-06-01T00:00:00Z");

  it("says a key is a key, and nothing about usage it does not have", () => {
    expect(accountSummary(account("k", "anthropic", { kind: "api_key" }), now)).toBe("API key");
  });

  it("still says when a key is set aside", () => {
    expect(accountSummary(account("k", "anthropic", { kind: "api_key", paused: true }), now)).toMatch(/^API key · set aside/);
  });

  it("names who is signed in to a subscription", () => {
    const signedIn = account("s", "claude", {
      identity: "sam@example.com",
      usage: [{ name: "weekly", used_percent: 10, resets_at: null }],
    });
    expect(accountSummary(signedIn, now)).toBe("sam@example.com · weekly 90% left");
    expect(accountSummary(account("s", "claude"), now)).toBe("no usage reported yet");
  });

  it("leaves out a limit that has reset since it was read", () => {
    const before = new Date(now - 30 * 60_000).toISOString();
    const later = new Date(now + 60 * 60_000).toISOString();
    const partly = account("s", "claude", {
      usage: [
        { name: "5 hour", used_percent: 42, resets_at: later },
        { name: "weekly", used_percent: 63, resets_at: before },
      ],
    });
    expect(usageSummary(partly, now)).toBe("5 hour 58% left");
    expect(isStale(partly.usage[1]!, now)).toBe(true);
    // Every limit reset since: as for an account with no reading.
    const allReset = account("s", "claude", { usage: [{ name: "weekly", used_percent: 63, resets_at: before }] });
    expect(usageSummary(allReset, now)).toBe("no usage reported yet");
    expect(accountSummary(allReset, now)).toBe(accountSummary(account("s", "claude"), now));
    // A key whose only limit reset says no more than a key without one.
    expect(accountSummary(account("k", "anthropic", { kind: "api_key", usage: allReset.usage }), now)).toBe("API key");
  });

  it("formats remaining percent, money, and API-key spend summaries", () => {
    expect(remainingPercent(0)).toBe(100);
    expect(remainingPercent(42)).toBe(58);
    expect(remainingPercent(100)).toBe(0);
    expect(remainingPercent(-5)).toBe(100);
    expect(remainingPercent(120)).toBe(0);

    expect(formatMoney(12.34)).toBe("$12.34");
    expect(formatMoney(12.34, "USD")).toBe("$12.34");
    expect(formatMoney(42.5, "CNY")).toBe("¥42.50");
    expect(formatMoney(10, "EUR")).toBe("EUR 10.00");
    expect(formatMoney(0.004, "USD")).toBe("<$0.01");
    expect(formatMoney(0.004, "CNY")).toBe("<¥0.01");
    expect(formatMoney(0, "USD")).toBe("$0.00");
    expect(formatMoney(-3, "USD")).toBe("$0.00");

    expect(spendSummary({ used: 12.34, limit: 50, currency: "USD" })).toBe("Used $12.34 / $50.00");
    expect(spendSummary({ used: 4.25, currency: "USD" })).toBe("Used $4.25");
    expect(spendSummary({ remaining: 42.5, currency: "USD" })).toBe("$42.50 left");
    expect(spendSummary({ remaining: 42.5, currency: "CNY" })).toBe("¥42.50 left");
    expect(spendSummary({ used: 0.004, currency: "USD" })).toBe("Used <$0.01");
    expect(spendSummary(null)).toBeNull();
    expect(spendSummary(undefined)).toBeNull();
    expect(spendSummary({})).toBeNull();
    expect(spendSummary({ limit: 50, currency: "USD" })).toBeNull();

    const withLimit = account("k", "openrouter", {
      kind: "api_key",
      spend: { used: 12.34, limit: 50, remaining: 37.66, currency: "USD", period: "monthly" },
    });
    expect(usageSummary(withLimit, now)).toBe("Used $12.34 / $50.00");
    expect(accountSummary(withLimit, now)).toBe("API key · Used $12.34 / $50.00");

    const balanceOnly = account("k2", "moonshot-api", {
      kind: "api_key",
      spend: { remaining: 42.5, currency: "CNY" },
    });
    expect(usageSummary(balanceOnly, now)).toBe("¥42.50 left");
    expect(accountSummary(balanceOnly, now)).toBe("API key · ¥42.50 left");

    expect(accountSummary(account("k3", "openrouter", { kind: "api_key", spend: {} }), now)).toBe("API key");
  });
});
