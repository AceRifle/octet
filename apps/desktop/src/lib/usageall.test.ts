// Usage of all the user's computers: those that are on counted together by
// default, the same account on two computers as one line (the same id, or
// the same service signed in as the same person), the choice of computers,
// and the ones that are off named as not counted. Then the tool servers'
// "Only on this computer", the line over them, and the skill too big to share.

import { describe, expect, it } from "vitest";

import { mergeUsage, notCountedWords, signedInAddress, type UsageFrom } from "./library";
import { ALL, HERE } from "./machines";
import { kindOf, openWithOthers, switches, until } from "./others.fixture";
import {
  LOCAL_ONLY,
  localServersWith,
  offersLocalSwitch,
  takesPart,
  TOO_BIG_ABOUT,
  TOO_BIG_TAG,
  TOOL_SERVERS_SEALED,
} from "./shared";
import type { Account, Settings, UsageTotal } from "./types";

const row = (provider: string, model: string, account: string | null, tokens: number): UsageTotal => ({
  provider,
  model,
  account,
  turns: 1,
  input_tokens: tokens,
  output_tokens: 0,
  cost_usd: null,
});
const account = (id: string, provider: string, label: string, identity: string) =>
  ({ id, provider, label, identity, kind: "subscription" }) as Account;

describe("usage of several computers, as one", () => {
  it("makes the same account on three computers one line, by id or by who is signed in", () => {
    const parts: UsageFrom[] = [
      {
        name: "This PC",
        accounts: [account("a1", "claude", "Personal", "sam@example.com (max)"), account("a2", "claude", "Work", "sam@work.example (team)")],
        history: { days: [{ date: "2026-11-17", rows: [row("claude", "opus", "a1", 100), row("claude", "opus", "a2", 10)] }], totals: [row("claude", "opus", "a1", 100), row("claude", "opus", "a2", 10)] },
      },
      {
        // The same subscription, signed in there itself: another id, the same person.
        name: "Server",
        accounts: [account("sa1", "claude", "Server", "Sam@Example.com (max)")],
        history: { days: [{ date: "2026-11-17", rows: [row("claude", "opus", "sa1", 40)] }], totals: [row("claude", "opus", "sa1", 40)] },
      },
      {
        // Signed in to the work subscription under the same id.
        name: "Laptop",
        accounts: [account("a2", "claude", "Laptop", "sam@work.example (team)")],
        history: { days: [{ date: "2026-11-16", rows: [row("claude", "opus", "a2", 5)] }], totals: [row("claude", "opus", "a2", 5)] },
      },
    ];
    const merged = mergeUsage(parts);
    expect(merged.totals.map((total) => [total.account, total.label, total.input_tokens, total.machines])).toEqual([
      ["a1", "Personal", 140, ["This PC", "Server"]],
      ["a2", "Work", 15, ["This PC", "Laptop"]],
    ]);
    expect(merged.days.map((day) => day.date)).toEqual(["2026-11-16", "2026-11-17"]);
    expect(merged.days[1]!.rows.find((entry) => entry.account === "a1")!.input_tokens).toBe(140);
    expect(signedInAddress("Sam@Example.com (max)")).toBe("sam@example.com");
    // The same person on another service is another account.
    expect(
      mergeUsage([
        { name: "This PC", accounts: [account("a3", "codex", "ChatGPT", "sam@example.com")], history: { days: [], totals: [row("codex", "gpt", "a3", 1)] } },
        { name: "Server", accounts: [account("sa1", "claude", "Server", "sam@example.com")], history: { days: [], totals: [row("claude", "opus", "sa1", 1)] } },
      ]).totals.map((total) => total.account),
    ).toEqual(["a3", "sa1"]);
  });

  it("names the computers that are not counted in one line", () => {
    expect(notCountedWords([])).toBeNull();
    expect(notCountedWords([{ name: "Laptop", why: "it is off" }])).toBe("Not counted: Laptop (it is off).");
    expect(
      notCountedWords([
        { name: "Laptop", why: "it is off" },
        { name: "Workshop", why: "it is closed to other devices" },
      ]),
    ).toBe("Not counted: Laptop (it is off) and Workshop (it is closed to other devices).");
  });

  it("counts all the computers that are on, and the choice counts one", async () => {
    const { store, mock, asked } = await openWithOthers();
    asked.length = 0;
    const all = await store.loadUsageEverywhere(30, ALL);
    expect(asked.filter((entry) => kindOf(entry.req) === "usage_history").map((entry) => entry.machine).sort()).toEqual(
      [null, mock.MOCK_SERVER].sort(),
    );
    expect(all.counted).toEqual(["This PC", "Server"]);
    expect(notCountedWords(all.notCounted)).toBe("Not counted: Laptop (it is off) and Workshop (it is closed to other devices).");
    // Server is signed in to the same Claude and ChatGPT subscriptions: one line each, used on both.
    const personal = all.history.totals.find((total) => total.account === "a1" && total.model === "opus")!;
    expect(personal.machines).toEqual(["This PC", "Server"]);
    expect(personal.label).toBe("Personal");
    expect(all.history.totals.some((total) => total.account === "sa1" || total.account === "sa2")).toBe(false);
    const here = await store.loadUsageEverywhere(30, HERE);
    expect(here.counted).toEqual(["This PC"]);
    expect(here.notCounted).toEqual([]);
    expect(personal.input_tokens).toBeGreaterThan(here.history.totals.find((total) => total.account === "a1" && total.model === "opus")!.input_tokens);

    const server = await store.loadUsageEverywhere(30, mock.MOCK_SERVER);
    expect(server.counted).toEqual(["Server"]);
    expect(server.history.totals.every((total) => total.machines.join() === "Server")).toBe(true);
    // A computer that is off, chosen alone, is said to be not counted.
    const laptop = await store.loadUsageEverywhere(30, mock.MOCK_LAPTOP);
    expect(laptop.counted).toEqual([]);
    expect(notCountedWords(laptop.notCounted)).toBe("Not counted: Laptop (it is off).");
  });

  it("counts a third computer once it is on, its account with the same id as one line", async () => {
    const { store, mock } = await openWithOthers();
    switches().laptop("on");
    await until(() => store.getState().machines[mock.MOCK_LAPTOP]!.accounts.length === 1, "Laptop never answered");
    const all = await store.loadUsageEverywhere(30, ALL);
    expect(all.counted).toEqual(["This PC", "Server", "Laptop"]);
    expect(notCountedWords(all.notCounted)).toBe("Not counted: Workshop (it is closed to other devices).");
    const work = all.history.totals.find((total) => total.account === "a2")!;
    expect(work.machines).toEqual(["This PC", "Laptop"]);
    expect(work.label).toBe("Work");
    expect(all.history.totals.some((total) => total.account === "la1")).toBe(false);
  });
});

describe("tool servers and skills on a computer of a Connect", () => {
  it("keeps one tool server on this computer only, and changes nothing else", async () => {
    const { store, asked } = await openWithOthers();
    const before = store.getState().settings!;
    expect(before.local_mcp_servers).toEqual(["notes-search"]);
    asked.length = 0;
    store.setToolServerLocal("github", true);
    const sent = asked
      .filter((entry) => kindOf(entry.req) === "set_settings")
      .map((entry) => (entry.req as { set_settings: { settings: Settings } }).set_settings.settings);
    expect(sent).toHaveLength(1);
    expect(sent[0]!.local_mcp_servers).toEqual(["github", "notes-search"]);
    const { local_mcp_servers: _a, ...restBefore } = before;
    const { local_mcp_servers: _b, ...restAfter } = sent[0]!;
    expect(restAfter).toEqual(restBefore);
    store.setToolServerLocal("notes-search", false);
    expect(store.getState().settings!.local_mcp_servers).toEqual(["github"]);
    expect(localServersWith(undefined, "x", false)).toEqual([]);
    expect(LOCAL_ONLY).toBe("Only on this computer");
  });

  it("says over the list that tool servers travel sealed only while this computer takes part", async () => {
    const { store } = await openWithOthers();
    await until(() => store.getState().connect?.shared != null, "the shared set never said how it stands");
    const connect = store.getState().connect!;
    expect(takesPart(connect)).toBe(true);
    expect(offersLocalSwitch(connect)).toBe(true);
    expect(TOOL_SERVERS_SEALED).toBe("Your tool servers and their keys are the same on all your computers. They travel sealed.");
    expect(takesPart({ ...connect, shared: { ...connect.shared!, state: "off" } })).toBe(false);
    expect(takesPart({ ...connect, shared: null })).toBe(false);
    expect(takesPart({ joined: null, shared: connect.shared })).toBe(false);
    expect(offersLocalSwitch({ joined: { ...connect.joined!, machine: false } })).toBe(false);
    expect(offersLocalSwitch({ joined: null })).toBe(false);
  });

  it("tags a skill that is too big to share, with the limits", async () => {
    const { store } = await openWithOthers();
    const skills = (await store.loadSkills(null)) ?? [];
    const big = skills.filter((skill) => skill.too_big_to_share === true);
    expect(big.length).toBeGreaterThan(0);
    expect(skills.some((skill) => skill.too_big_to_share !== true)).toBe(true);
    expect(TOO_BIG_TAG).toBe("not shared — too big");
    expect(TOO_BIG_ABOUT).toMatch(/1 MB/);
    expect(TOO_BIG_ABOUT).toMatch(/200 files/);
  });
});

describe("All usage KPIs and layout", () => {
  it("computes total tokens, active days, reported cost and top provider", async () => {
    const { usageKpis } = await import("../components/UsagePage");
    const history = mergeUsage([
      {
        name: "This PC",
        accounts: [account("a1", "claude", "Personal", "sam@example.com")],
        history: {
          days: [
            { date: "2026-12-01", rows: [{ ...row("claude", "opus", "a1", 800), output_tokens: 200, cost_usd: 1.5 }] },
            { date: "2026-12-02", rows: [{ ...row("codex", "gpt-5", null, 300), output_tokens: 100, turns: 2 }] },
          ],
          totals: [
            { ...row("claude", "opus", "a1", 800), output_tokens: 200, cost_usd: 1.5 },
            { ...row("codex", "gpt-5", null, 300), output_tokens: 100, turns: 2 },
          ],
        },
      },
    ]);
    const kpi = usageKpis(history, 30, [
      { provider: "claude", name: "Claude Code", models: [] },
      { provider: "codex", name: "Codex", models: [] },
    ]);
    expect(kpi.totalTokens).toBe(1400);
    expect(kpi.inputTokens).toBe(1100);
    expect(kpi.outputTokens).toBe(300);
    expect(kpi.turns).toBe(3);
    expect(kpi.activeDays).toBe(2);
    expect(kpi.period).toBe(30);
    expect(kpi.cost).toBe("$1.50");
    expect(kpi.topProvider).toEqual({ name: "Claude Code", share: 71 });
  });
});
