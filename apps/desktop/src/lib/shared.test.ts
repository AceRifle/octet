// Settings → Connect, "What your computers share": the words, and using or
// dropping a kept version against the stand-in.

import { describe, expect, it } from "vitest";

import { openWithOthers, switches, until } from "./others.fixture";
import {
  changedLast,
  countWords,
  DROP_QUESTION,
  KEPT_LEAD,
  keptWords,
  mayChoose,
  notSharedWords,
  secretsWords,
  standingWords,
  whenWords,
} from "./shared";
import type { SharedHere, SharedOverview } from "./types";

type Item = SharedOverview["items"][number];
const NOW = new Date(2026, 10, 18, 15, 0).getTime();
const at = (day: number, hour: number, minute = 0) => new Date(2026, 10, day, hour, minute).toISOString();
const item = (kind: string, name: string, more: Partial<Item> = {}): Item => ({
  kind,
  name,
  deleted: false,
  by: "PC",
  at: at(18, 14, 2),
  ...more,
});
const here = (more: Partial<SharedHere> = {}): SharedHere => ({ state: "in_step", why: null, unfit: [], failed: [], refused: [], ...more });

describe("what the computers share, in words", () => {
  it("says how this computer stands", () => {
    expect(standingWords(here())).toBe("In step with your other computers.");
    expect(standingWords(here({ state: "catching_up" }))).toBe("Catching up.");
    expect(standingWords(here({ state: "off", why: "its Octet is older than the others." }))).toBe(
      "This computer does not take part: its Octet is older than the others.",
    );
    expect(standingWords(null)).toBeNull();
    expect(secretsWords("has_key")).toBe("API keys and tool servers are shared sealed; this computer has the key.");
    expect(secretsWords("waiting")).toBe(
      "API keys and tool servers are shared sealed; this computer is waiting for the key from another of your computers.",
    );
    expect(secretsWords(null)).toBeNull();
  });

  it("counts for one and for many", () => {
    const many = [
      ...["a", "b", "c"].map((name) => item("profile", name)),
      ...["a", "b", "c", "d", "e"].map((name) => item("skill", name)),
      item("agent", "x"),
      item("agent", "y"),
      item("command", "ship"),
      item("rules", "rules"),
      ...["failover", "notifications", "sub_agents", "house_rules"].map((name) => item("setting", name)),
      item("account", "k1"),
      item("account", "k2"),
      item("tool_server", "github"),
      // Neither a removed one nor who is signed in where is counted.
      item("skill", "gone", { deleted: true }),
      item("signed_in", "claude"),
    ];
    expect(countWords(many)).toBe(
      "3 Model Profiles, 5 skills, 2 agents, 1 command, the working rules, 4 switches, 2 API-key accounts, 1 tool server",
    );
    expect(countWords([item("profile", "a"), item("skill", "a"), item("agent", "a"), item("setting", "failover")])).toBe(
      "1 Model Profile, 1 skill, 1 agent, 1 switch",
    );
    expect(countWords([item("account", "k1"), item("command", "a"), item("command", "b")])).toBe("2 commands, 1 API-key account");
    expect(countWords([])).toBe("Nothing yet.");
  });

  it("lists the ten newest changes, removals said as such", () => {
    const items = [
      item("skill", "review", { by: "PC", at: at(18, 14, 2) }),
      item("skill", "old", { by: "Server", at: at(17, 9, 15), deleted: true }),
      item("setting", "failover", { by: "Laptop", at: at(12, 8, 5) }),
      item("account", "k1", { by: "PC", at: at(11, 8) }),
      ...Array.from({ length: 10 }, (_, index) => item("agent", `a${index}`, { at: at(1, 10, index) })),
    ];
    const lines = changedLast(items, [{ id: "k1", label: "Work key" } as never], NOW);
    expect(lines).toHaveLength(10);
    expect(lines.slice(0, 4)).toEqual([
      "the skill review — from PC, today 14:02",
      "the skill old — removed by Server, yesterday 09:15",
      "the switch “Carry on with the next account” — from Laptop, 12 Nov 08:05",
      "the API-key account Work key — from PC, 11 Nov 08:00",
    ]);
    expect(whenWords(at(18, 7, 30), NOW)).toBe("today 07:30");
  });

  it("says what each kept version is, whose, and what it lost to", () => {
    expect(KEPT_LEAD).toBe(
      "Two of your computers changed the same thing while they were apart. The later change is in use on all of them; the other version is kept here until you choose.",
    );
    expect(DROP_QUESTION).toBe("Drop this version? It cannot be brought back.");
    const items = [item("skill", "review", { by: "This PC", at: at(18, 14, 30) }), item("agent", "tidy", { deleted: true, at: at(18, 12) })];
    const kept = { id: "k1", kind: "skill", name: "review", by: "Laptop", at: at(18, 14, 2), lost_to: "This PC", lost_to_deletion: false };
    expect(keptWords(kept, items, [], NOW)).toEqual({
      what: "the skill review",
      whose: "from Laptop, today 14:02",
      lost: "This PC changed it later",
    });
    expect(
      keptWords({ ...kept, kind: "agent", name: "tidy", at: at(18, 11), lost_to_deletion: true }, items, [], NOW).lost,
    ).toBe("This PC removed it later");
    // Kept by a Connect from before it said so: newer, and still not in use,
    // is taken to mean its computer had only just met the others.
    expect(keptWords({ ...kept, at: at(18, 14, 45) }, items, [], NOW).lost).toBe(
      "Laptop met your other computers for the first time; This PC's version was there first",
    );
    expect(keptWords({ ...kept, at: at(18, 14, 45), newcomer: null }, items, [], NOW).lost).toBe(
      "Laptop met your other computers for the first time; This PC's version was there first",
    );
    // Connect says it: its word goes, whatever the times are.
    expect(keptWords({ ...kept, newcomer: true }, items, [], NOW).lost).toBe(
      "Laptop met your other computers for the first time; This PC's version was there first",
    );
    expect(keptWords({ ...kept, at: at(18, 14, 45), newcomer: false }, items, [], NOW).lost).toBe(
      "This PC changed it later",
    );
    expect(keptWords({ ...kept, lost_to_deletion: true, newcomer: false }, items, [], NOW).lost).toBe(
      "This PC removed it later",
    );
    // What a computer says it is signed in to is never named by its raw name.
    expect(keptWords({ ...kept, kind: "signed_in", name: "d_bb69p4zffnuw.01a1eff3" }, items, [], NOW).what).toBe(
      "what a computer says it is signed in to",
    );
  });

  it("says what could not be shared from here, with the program's sentences", () => {
    expect(
      notSharedWords(
        here({
          unfit: [{ kind: "skill", name: "video-notes", why: "Its folder is larger than a shared skill may be (1 MB)." }],
          failed: [{ kind: "agent", name: "tidy", why: "Its file could not be written." }],
          refused: [{ kind: "command", name: "ship", why: "Connect is full." }],
        }),
      ),
    ).toEqual([
      "the skill video-notes — Its folder is larger than a shared skill may be (1 MB).",
      "the agent tidy — arrived, but could not be taken in here: Its file could not be written.",
      "the command /ship — changed here, but Connect did not take it: Connect is full.",
    ]);
  });

  it("offers the choice only to a device that may do everything", () => {
    expect(mayChoose("everything")).toBe(true);
    expect(mayChoose("look")).toBe(false);
    expect(mayChoose(null)).toBe(false);
  });
});

describe("the kept versions, against the stand-in", () => {
  it("uses a kept version: it is in use from then on, and no longer kept", async () => {
    const { store } = await openWithOthers();
    expect(standingWords(store.getState().connect!.shared)).toBe("In step with your other computers.");
    const before = await store.loadShared();
    expect(before.kept.map((entry) => entry.id)).toEqual(["k1"]);
    const after = await store.chooseKeptVersion("k1");
    expect(after.kept).toEqual([]);
    const review = after.items.find((entry) => entry.kind === "skill" && entry.name === "review")!;
    expect(review.by).toBe("Laptop");
    expect(changedLast(after.items)[0]).toMatch(/^the skill review — from Laptop, today \d\d:\d\d$/);
    // It is gone for good: a second try says so.
    await expect(store.chooseKeptVersion("k1")).rejects.toThrow("That kept version is not there any more.");
  });

  it("drops a kept version: what is in use stays", async () => {
    const { store } = await openWithOthers();
    const before = await store.loadShared();
    const after = await store.dropKeptVersion("k1");
    expect(after.kept).toEqual([]);
    expect(after.items).toEqual(before.items);
  });

  it("shows a device that may only look the versions, and no choice", async () => {
    const { store } = await openWithOthers();
    switches().rights("look");
    await until(() => store.getState().connect?.rights === "look", "the rights never changed");
    expect(mayChoose(store.getState().connect!.rights)).toBe(false);
    expect((await store.loadShared()).kept).toHaveLength(1);
  });
});
