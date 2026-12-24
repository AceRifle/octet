import { describe, expect, it } from "vitest";

import {
  automationForm,
  automationOf,
  automationProblem,
  automationsOf,
  fromDateTimeLocal,
  NEW_SCHEDULE,
  nextRunWords,
  runTitle,
  scheduleForm,
  scheduleOf,
  scheduleProblem,
  scheduleWords,
  tidyDays,
  toDateTimeLocal,
  toggleDay,
  toLookAt,
  toLookAtWords,
  type AutomationForm,
  type ScheduleForm,
} from "./automations";
import type { Automation, Schedule } from "./types";

describe("a schedule in words", () => {
  it("says minutes and whole hours", () => {
    expect(scheduleWords({ kind: "every", minutes: 30 })).toBe("Every 30 minutes");
    expect(scheduleWords({ kind: "every", minutes: 60 })).toBe("Every hour");
    expect(scheduleWords({ kind: "every", minutes: 120 })).toBe("Every 2 hours");
    expect(scheduleWords({ kind: "every", minutes: 90 })).toBe("Every 90 minutes");
    expect(scheduleWords({ kind: "every", minutes: 1 })).toBe("Every minute");
  });

  it("says the days of a time of day", () => {
    expect(scheduleWords({ kind: "daily", hour: 9, minute: 0 })).toBe("Every day at 09:00");
    expect(scheduleWords({ kind: "daily", hour: 9, minute: 0, days: [] })).toBe("Every day at 09:00");
    expect(scheduleWords({ kind: "daily", hour: 9, minute: 0, days: [1, 2, 3, 4, 5, 6, 7] })).toBe("Every day at 09:00");
    expect(scheduleWords({ kind: "daily", hour: 9, minute: 0, days: [1, 2, 3, 4, 5] })).toBe("Weekdays at 09:00");
    expect(scheduleWords({ kind: "daily", hour: 10, minute: 15, days: [7, 6] })).toBe("Weekends at 10:15");
    expect(scheduleWords({ kind: "daily", hour: 18, minute: 30, days: [3, 1] })).toBe("Mon, Wed at 18:30");
    expect(scheduleWords({ kind: "daily", hour: 0, minute: 5, days: [7] })).toBe("Sun at 00:05");
  });

  it("keeps each day once, in the order of the week, and drops what is not a day", () => {
    expect(tidyDays([5, 1, 5, 0, 8, 3])).toEqual([1, 3, 5]);
    expect(tidyDays(undefined)).toEqual([]);
  });

  it("formats a one-time schedule in local time", () => {
    const at = new Date(2026, 11, 16, 9, 0, 0).toISOString();
    expect(scheduleWords({ kind: "once", at })).toBe("Once · 16 Dec 09:00");
  });
});

describe("the next run in words", () => {
  // In this computer's time, whatever that is: a Monday morning.
  const now = new Date(2026, 10, 16, 8, 0, 0).getTime();
  const at = (day: number, hour: number, minute: number, month = 10) => new Date(2026, month, day, hour, minute, 0).toISOString();

  it("counts the minutes when it is soon", () => {
    expect(nextRunWords(at(16, 8, 12), now)).toBe("in 12 min");
    expect(nextRunWords(at(16, 8, 59), now)).toBe("in 59 min");
    expect(nextRunWords(new Date(now + 20_000).toISOString(), now)).toBe("in 1 min");
  });

  it("names the day and the time when it is later", () => {
    expect(nextRunWords(at(16, 9, 0), now)).toBe("today 09:00");
    expect(nextRunWords(at(16, 18, 30), now)).toBe("today 18:30");
    expect(nextRunWords(at(17, 9, 0), now)).toBe("tomorrow 09:00");
    expect(nextRunWords(at(18, 9, 0), now)).toBe("Wed 09:00");
    expect(nextRunWords(at(22, 7, 5), now)).toBe("Sun 07:05");
    expect(nextRunWords(at(23, 9, 0), now)).toBe("23 Nov 09:00");
    expect(nextRunWords(at(12, 9, 0, 11), now)).toBe("12 Dec 09:00");
  });

  it("says tomorrow just after midnight too", () => {
    const late = new Date(2026, 10, 16, 23, 30, 0).getTime();
    expect(nextRunWords(at(17, 0, 45), late)).toBe("tomorrow 00:45");
    expect(nextRunWords(at(17, 0, 10), late)).toBe("in 40 min");
  });

  it("says so when the time has come or is not known", () => {
    expect(nextRunWords(at(16, 7, 0), now)).toBe("any moment now");
    expect(nextRunWords(new Date(now).toISOString(), now)).toBe("any moment now");
    expect(nextRunWords(null, now)).toBeNull();
    expect(nextRunWords(undefined, now)).toBeNull();
    expect(nextRunWords("not a time", now)).toBeNull();
  });

  it("titles a run with its day and time", () => {
    expect(runTitle("Morning summary", new Date(2026, 10, 6, 9, 5))).toBe("Morning summary · 6 Nov 09:05");
  });
});

describe("the schedule form", () => {
  const every = (amount: string, unit: ScheduleForm["unit"]): ScheduleForm => ({ ...NEW_SCHEDULE, kind: "every", amount, unit });
  const daily = (time: string, days: number[] = []): ScheduleForm => ({ ...NEW_SCHEDULE, kind: "daily", time, days });

  it("shows whole hours as hours and the rest as minutes", () => {
    expect(scheduleForm({ kind: "every", minutes: 30 })).toMatchObject({ kind: "every", amount: "30", unit: "minutes" });
    expect(scheduleForm({ kind: "every", minutes: 120 })).toMatchObject({ kind: "every", amount: "2", unit: "hours" });
    expect(scheduleForm({ kind: "every", minutes: 90 })).toMatchObject({ kind: "every", amount: "90", unit: "minutes" });
  });

  it("turns hours back into minutes", () => {
    expect(scheduleOf(every("2", "hours"))).toEqual({ kind: "every", minutes: 120 });
    expect(scheduleOf(every(" 45 ", "minutes"))).toEqual({ kind: "every", minutes: 45 });
  });

  it("shows a time of day with its day chips", () => {
    expect(scheduleForm({ kind: "daily", hour: 9, minute: 5, days: [3, 1] })).toMatchObject({
      kind: "daily",
      time: "09:05",
      days: [1, 3],
    });
    expect(scheduleForm({ kind: "daily", hour: 18, minute: 30 })).toMatchObject({ time: "18:30", days: [] });
  });

  it("turns a time and day chips back into a schedule", () => {
    expect(scheduleOf(daily("18:30", [3, 1]))).toEqual({ kind: "daily", hour: 18, minute: 30, days: [1, 3] });
    // No chip selected: every day.
    expect(scheduleOf(daily("09:00"))).toEqual({ kind: "daily", hour: 9, minute: 0, days: [] });
  });

  it("comes back the same after a round trip", () => {
    const schedules: Schedule[] = [
      { kind: "every", minutes: 5 },
      { kind: "every", minutes: 1440 },
      { kind: "daily", hour: 0, minute: 0, days: [] },
      { kind: "daily", hour: 23, minute: 59, days: [1, 2, 3, 4, 5] },
    ];
    for (const schedule of schedules) expect(scheduleOf(scheduleForm(schedule))).toEqual(schedule);
  });

  it("switches day chips on and off", () => {
    expect(toggleDay([], 3)).toEqual([3]);
    expect(toggleDay([3], 1)).toEqual([1, 3]);
    expect(toggleDay([1, 3], 3)).toEqual([1]);
  });

  it("refuses what the engine would refuse", () => {
    expect(scheduleProblem(every("5", "minutes"))).toBeNull();
    expect(scheduleProblem(every("1", "hours"))).toBeNull();
    expect(scheduleProblem(every("4", "minutes"))).toMatch(/every 5 minutes/);
    expect(scheduleProblem(every("0", "hours"))).toMatch(/every 5 minutes/);
    expect(scheduleProblem(every("", "minutes"))).toMatch(/whole number/);
    expect(scheduleProblem(every("2.5", "hours"))).toMatch(/whole number/);
    expect(scheduleProblem(every("-10", "minutes"))).toMatch(/whole number/);
    expect(scheduleProblem(every("soon", "minutes"))).toMatch(/whole number/);
    expect(scheduleProblem(daily("09:00"))).toBeNull();
    expect(scheduleProblem(daily("23:59", [1, 7]))).toBeNull();
    expect(scheduleProblem(daily(""))).toMatch(/what time/);
    expect(scheduleProblem(daily("24:00"))).toMatch(/what time/);
    expect(scheduleProblem(daily("12:60"))).toMatch(/what time/);
    expect(scheduleProblem(daily("09:00", [0]))).toMatch(/Monday to Sunday/);
    expect(scheduleProblem(daily("09:00", [8]))).toMatch(/Monday to Sunday/);
  });

  it("does not mind what is in the kind that is not chosen", () => {
    expect(scheduleProblem({ ...daily("09:00"), amount: "" })).toBeNull();
    expect(scheduleProblem({ ...every("30", "minutes"), time: "" })).toBeNull();
  });

  it("round-trips a Once schedule via datetime-local", () => {
    const local = "2026-12-16T09:05";
    const iso = fromDateTimeLocal(local);
    expect(iso).not.toBeNull();
    expect(toDateTimeLocal(iso!)).toBe(local);
    const once: Schedule = { kind: "once", at: iso! };
    expect(scheduleOf(scheduleForm(once))).toEqual(once);
    expect(scheduleProblem({ ...NEW_SCHEDULE, kind: "once", at: "" })).toMatch(/date and time/i);
    expect(scheduleProblem({ ...NEW_SCHEDULE, kind: "once", at: local })).toBeNull();
  });
});

describe("the automation editor", () => {
  const filled: AutomationForm = {
    name: " Morning summary ",
    prompt: " /summarise yesterday's commits ",
    project: "C:\\Projects\\shop",
    target: { provider: "claude", model: "opus", effort: "high" },
    profile: null,
    permission: "ask",
    isolation: "auto",
    schedule: { ...NEW_SCHEDULE, kind: "daily", time: "09:00", days: [1, 2, 3, 4, 5] },
    reuseThread: false,
    effort: "",
    gateCommand: "",
    quietIfUnchanged: false,
    singlePin: false,
    followModel: false,
  };

  it("says what is missing, one thing at a time", () => {
    expect(automationProblem(filled)).toBeNull();
    expect(automationProblem({ ...filled, name: "  " })).toMatch(/name/);
    expect(automationProblem({ ...filled, prompt: "\n" })).toMatch(/what it should do/);
    expect(automationProblem({ ...filled, project: null })).toMatch(/project folder/);
    expect(automationProblem({ ...filled, project: " " })).toMatch(/project folder/);
    expect(automationProblem({ ...filled, schedule: { ...NEW_SCHEDULE, kind: "every", amount: "2" } })).toMatch(/every 5 minutes/);
  });

  it("makes a new automation with an empty id, switched on", () => {
    expect(automationOf(filled, null)).toEqual({
      id: "",
      enabled: true,
      name: "Morning summary",
      prompt: "/summarise yesterday's commits",
      project_dir: "C:\\Projects\\shop",
      target: { provider: "claude", model: "opus", effort: "high" },
      profile: null,
      permission: "ask",
      isolation: "auto",
      schedule: { kind: "daily", hour: 9, minute: 0, days: [1, 2, 3, 4, 5] },
      reuse_thread: false,
      thread_id: null,
      effort: null,
      gate_command: null,
      quiet_if_unchanged: false,
      single_pin: false,
      follow_model: false,
    });
  });

  it("serializes reuse_thread, thread_id and effort", () => {
    const original: Automation = {
      id: "au9",
      name: "Reuse",
      prompt: "go",
      project_dir: "C:\\p",
      schedule: { kind: "every", minutes: 30 },
      enabled: true,
      reuse_thread: true,
      thread_id: "t-reuse",
      effort: "high",
    };
    const form = automationForm(original, { project: null, target: null, profile: null });
    expect(form.reuseThread).toBe(true);
    expect(form.effort).toBe("high");
    expect(automationOf(form, original)).toMatchObject({
      reuse_thread: true,
      thread_id: "t-reuse",
      effort: "high",
    });
    expect(automationOf({ ...form, reuseThread: false, effort: " " }, original)).toMatchObject({
      reuse_thread: false,
      thread_id: null,
      effort: null,
      gate_command: null,
      quiet_if_unchanged: false,
      single_pin: false,
      follow_model: false,
    });
  });

  it("keeps the id, the switch and the run times of the one being changed", () => {
    const original: Automation = {
      id: "au1",
      name: "Old name",
      prompt: "old",
      project_dir: "C:\\old",
      schedule: { kind: "every", minutes: 30 },
      enabled: false,
      last_run: "2026-11-16T08:00:00Z",
      last_thread: "t8",
      next_run: "2026-11-16T08:30:00Z",
    };
    expect(automationOf(filled, original)).toMatchObject({
      id: "au1",
      enabled: false,
      last_run: "2026-11-16T08:00:00Z",
      last_thread: "t8",
      name: "Morning summary",
    });
  });

  it("sends a profile instead of a model, never both", () => {
    expect(automationOf({ ...filled, profile: "coder" }, null)).toMatchObject({ profile: "coder", target: null });
  });

  it("starts a new one from what new threads start with", () => {
    const target = { provider: "claude", model: "opus" };
    expect(automationForm(null, { project: "C:\\p", target, profile: null })).toMatchObject({
      name: "",
      project: "C:\\p",
      target,
      profile: null,
      permission: "ask",
      isolation: "auto",
    });
    expect(automationForm(null, { project: null, target, profile: "coder" })).toMatchObject({ target: null, profile: "coder" });
  });

  it("opens an existing one with the engine's defaults for what it left out", () => {
    const form = automationForm(
      { id: "au2", name: "Tidy", prompt: "tidy up", project_dir: "C:\\p", schedule: { kind: "every", minutes: 120 }, enabled: true },
      { project: "C:\\other", target: { provider: "codex", model: "x" }, profile: null },
    );
    expect(form).toMatchObject({
      name: "Tidy",
      project: "C:\\p",
      target: null,
      profile: null,
      permission: "ask",
      isolation: "auto",
      schedule: { kind: "every", amount: "2", unit: "hours" },
    });
  });
});

describe("what the engine sent", () => {
  it("fills in what is missing and leaves out what cannot be read", () => {
    const list = automationsOf([
      { id: "a", name: "One", prompt: "p", project_dir: "C:\\p", schedule: { kind: "every", minutes: 30 } },
      { id: "b", name: "Two", prompt: "p", project_dir: "C:\\p", schedule: { kind: "daily", hour: 9, minute: 0 }, enabled: false },
      { id: "o", name: "Once", prompt: "p", project_dir: "C:\\p", schedule: { kind: "once", at: "2026-12-16T09:00:00Z" }, reuse_thread: true, effort: "high" },
      { id: "c", name: "Later kind", schedule: { kind: "monthly", day: 1 } },
      { name: "No id", schedule: { kind: "every", minutes: 30 } },
      "nonsense",
      null,
    ]);
    expect(list.map((entry) => entry.id)).toEqual(["a", "b", "o"]);
    expect(list[0]!.enabled).toBe(true);
    expect(list[1]!.enabled).toBe(false);
    expect(list[1]!.schedule).toEqual({ kind: "daily", hour: 9, minute: 0, days: [] });
    expect(list[2]!.schedule).toEqual({ kind: "once", at: "2026-12-16T09:00:00Z" });
    expect(list[2]!.reuse_thread).toBe(true);
    expect(list[2]!.effort).toBe("high");
  });

  it("reads anything else as no automations", () => {
    expect(automationsOf(undefined)).toEqual([]);
    expect(automationsOf({})).toEqual([]);
  });
});

describe("threads to look at", () => {
  const thread = (id: string, more: { archived?: boolean; parent?: string | null; unread?: boolean } = {}) => ({
    meta: { id, archived: more.archived ?? false, parent: more.parent ?? null, unread: more.unread },
  });

  it("counts what the engine marked and what this window noticed, once each, excluding archived and sub-agents", () => {
    const threads = {
      a: thread("a", { unread: true }),
      b: thread("b"),
      c: thread("c", { unread: true }),
      d: thread("d", { unread: true, archived: true }),
      e: thread("e"),
      sub1: thread("sub1", { parent: "a", unread: true }),
      sub2: thread("sub2", { parent: "a" }),
    };
    expect(toLookAt(threads, { b: true, c: true, sub2: true }).map((entry) => entry.meta.id)).toEqual(["a", "b", "c"]);
    expect(toLookAt(threads, {})).toHaveLength(2);
    expect(toLookAt({}, { gone: true })).toEqual([]);
  });

  it("says how many", () => {
    expect(toLookAtWords(3)).toBe("3 to look at");
    expect(toLookAtWords(1)).toBe("1 to look at");
  });
});
