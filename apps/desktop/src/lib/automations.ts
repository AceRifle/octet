// Automations: work Octet starts by itself on a schedule. How a schedule and
// a run time are said in words, and the form an automation is written in.
// Nothing here touches the screen, so it can be tested on its own.

import type { Automation, Isolation, PermissionMode, Schedule, Target } from "./types";

/** The engine's smallest "every so many minutes". */
export const MIN_MINUTES = 5;

/** The days of the week as the engine counts them: 1 = Monday … 7 = Sunday. */
export const DAYS: { day: number; short: string; long: string }[] = [
  { day: 1, short: "Mon", long: "Monday" },
  { day: 2, short: "Tue", long: "Tuesday" },
  { day: 3, short: "Wed", long: "Wednesday" },
  { day: 4, short: "Thu", long: "Thursday" },
  { day: 5, short: "Fri", long: "Friday" },
  { day: 6, short: "Sat", long: "Saturday" },
  { day: 7, short: "Sun", long: "Sunday" },
];

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

const two = (value: number) => String(value).padStart(2, "0");

/** `09:05`. */
export function clock(hour: number, minute: number): string {
  return `${two(hour)}:${two(minute)}`;
}

/** The days of a schedule, each once, in the order of the week; anything that is not a day is left out. */
export function tidyDays(days: readonly number[] | undefined | null): number[] {
  return DAYS.map((entry) => entry.day).filter((day) => (days ?? []).includes(day));
}

function count(value: number, one: string, many: string): string {
  return value === 1 ? one : `${value} ${many}`;
}

/** A schedule in words: `Every 30 minutes`, `Weekdays at 09:00`, `Once · 16 Dec 09:00`. */
export function scheduleWords(schedule: Schedule): string {
  if (schedule.kind === "every") {
    const minutes = schedule.minutes;
    if (minutes >= 60 && minutes % 60 === 0) return `Every ${count(minutes / 60, "hour", "hours")}`;
    return `Every ${count(minutes, "minute", "minutes")}`;
  }
  if (schedule.kind === "once") {
    const time = Date.parse(schedule.at);
    if (Number.isNaN(time)) return "Once";
    const date = new Date(time);
    return `Once · ${date.getDate()} ${MONTHS[date.getMonth()]} ${clock(date.getHours(), date.getMinutes())}`;
  }
  const at = clock(schedule.hour, schedule.minute);
  const days = tidyDays(schedule.days);
  if (days.length === 0 || days.length === 7) return `Every day at ${at}`;
  const key = days.join("");
  if (key === "12345") return `Weekdays at ${at}`;
  if (key === "67") return `Weekends at ${at}`;
  return `${days.map((day) => DAYS[day - 1]!.short).join(", ")} at ${at}`;
}

/** Convert a UTC ISO timestamp to a local `YYYY-MM-DDTHH:MM` string for `<input type="datetime-local">`. */
export function toDateTimeLocal(iso: string): string {
  const time = Date.parse(iso);
  if (Number.isNaN(time)) return "";
  const date = new Date(time);
  return `${date.getFullYear()}-${two(date.getMonth() + 1)}-${two(date.getDate())}T${two(date.getHours())}:${two(date.getMinutes())}`;
}

/** Convert a local `YYYY-MM-DDTHH:MM` string from `<input type="datetime-local">` to a UTC ISO string. */
export function fromDateTimeLocal(local: string): string | null {
  const match = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})$/.exec(local.trim());
  if (!match) return null;
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  const hour = Number(match[4]);
  const minute = Number(match[5]);
  if (month < 1 || month > 12 || day < 1 || day > 31 || hour > 23 || minute > 59) return null;
  const date = new Date(year, month - 1, day, hour, minute, 0, 0);
  if (
    Number.isNaN(date.getTime()) ||
    date.getFullYear() !== year ||
    date.getMonth() !== month - 1 ||
    date.getDate() !== day ||
    date.getHours() !== hour ||
    date.getMinutes() !== minute
  ) {
    return null;
  }
  return date.toISOString();
}

/** The days between two moments as the calendar of this computer counts them. */
function daysApart(from: Date, to: Date): number {
  const start = new Date(from.getFullYear(), from.getMonth(), from.getDate()).getTime();
  const end = new Date(to.getFullYear(), to.getMonth(), to.getDate()).getTime();
  return Math.round((end - start) / 86_400_000);
}

/**
 * When the next run is, as someone would say it: `in 12 min`, `today 18:30`,
 * `tomorrow 09:00`, `Wed 09:00`, `12 Dec 09:00`. `null` when the engine named
 * no time.
 */
export function nextRunWords(when: string | null | undefined, now = Date.now()): string | null {
  if (when === null || when === undefined) return null;
  const time = Date.parse(when);
  if (Number.isNaN(time)) return null;
  const minutes = Math.ceil((time - now) / 60_000);
  if (minutes <= 0) return "any moment now";
  if (minutes < 60) return `in ${minutes} min`;
  const date = new Date(time);
  const at = clock(date.getHours(), date.getMinutes());
  const apart = daysApart(new Date(now), date);
  if (apart === 0) return `today ${at}`;
  if (apart === 1) return `tomorrow ${at}`;
  // Monday is 1 for the engine and for `DAYS`; Sunday is 0 for the browser.
  if (apart < 7) return `${DAYS[(date.getDay() + 6) % 7]!.short} ${at}`;
  return `${date.getDate()} ${MONTHS[date.getMonth()]} ${at}`;
}

/** The title an automation's thread is given: `<name> · 16 Nov 09:00`. */
export function runTitle(name: string, when: Date): string {
  return `${name} · ${when.getDate()} ${MONTHS[when.getMonth()]} ${clock(when.getHours(), when.getMinutes())}`;
}

// ───────────────────────── the schedule, as it is filled in ─────────────────────────

/** A schedule the way the editor shows it: all kinds stay filled in while one is chosen. */
export interface ScheduleForm {
  kind: "every" | "daily" | "once";
  /** How many, as typed. */
  amount: string;
  unit: "minutes" | "hours";
  /** `HH:MM`, as a time field gives it. */
  time: string;
  /** None selected: every day. */
  days: number[];
  /** `YYYY-MM-DDTHH:MM` in local time, as a datetime-local field gives it. */
  at: string;
}

export const NEW_SCHEDULE: ScheduleForm = { kind: "daily", amount: "30", unit: "minutes", time: "09:00", days: [], at: "" };

/** A schedule as the editor shows it. Whole hours are shown as hours. */
export function scheduleForm(schedule: Schedule): ScheduleForm {
  if (schedule.kind === "every") {
    const hours = schedule.minutes >= 60 && schedule.minutes % 60 === 0;
    return {
      ...NEW_SCHEDULE,
      kind: "every",
      amount: String(hours ? schedule.minutes / 60 : schedule.minutes),
      unit: hours ? "hours" : "minutes",
    };
  }
  if (schedule.kind === "once") {
    return { ...NEW_SCHEDULE, kind: "once", at: toDateTimeLocal(schedule.at) };
  }
  return { ...NEW_SCHEDULE, kind: "daily", time: clock(schedule.hour, schedule.minute), days: tidyDays(schedule.days) };
}

/** What is wrong with a schedule as filled in, as a sentence; `null` when nothing is. */
export function scheduleProblem(form: ScheduleForm): string | null {
  if (form.kind === "every") {
    if (!/^\d{1,6}$/.test(form.amount.trim())) return "Say how often it should run, as a whole number.";
    const minutes = Number(form.amount.trim()) * (form.unit === "hours" ? 60 : 1);
    if (minutes < MIN_MINUTES) return `It cannot run more often than every ${MIN_MINUTES} minutes.`;
    return null;
  }
  if (form.kind === "once") {
    if (fromDateTimeLocal(form.at) === null) return "Choose a date and time for the automation to run.";
    return null;
  }
  const found = /^(\d{1,2}):(\d{2})$/.exec(form.time.trim());
  if (!found || Number(found[1]) > 23 || Number(found[2]) > 59) {
    return "Say at what time it should run, for example 09:00.";
  }
  if (form.days.some((day) => !Number.isInteger(day) || day < 1 || day > 7)) return "Choose the days from Monday to Sunday.";
  return null;
}

/** The schedule the engine is given. Only for a form `scheduleProblem` has nothing to say about. */
export function scheduleOf(form: ScheduleForm): Schedule {
  if (form.kind === "every") {
    return { kind: "every", minutes: Number(form.amount.trim()) * (form.unit === "hours" ? 60 : 1) };
  }
  if (form.kind === "once") {
    return { kind: "once", at: fromDateTimeLocal(form.at) ?? "" };
  }
  const [hour, minute] = form.time.trim().split(":").map(Number);
  return { kind: "daily", hour: hour ?? 0, minute: minute ?? 0, days: tidyDays(form.days) };
}

/** A day chip was clicked: in when it was out, out when it was in. */
export function toggleDay(days: readonly number[], day: number): number[] {
  return tidyDays(days.includes(day) ? days.filter((entry) => entry !== day) : [...days, day]);
}

// ───────────────────────── an automation, as it is filled in ─────────────────────────

export interface AutomationForm {
  name: string;
  prompt: string;
  /** `null`: no folder chosen yet. */
  project: string | null;
  /** Both `null`: the default for new threads. */
  target: Target | null;
  profile: string | null;
  permission: PermissionMode;
  isolation: Isolation;
  schedule: ScheduleForm;
  /** Reuse the same thread on each run, starting fresh each time. */
  reuseThread: boolean;
  /** Reasoning effort override (`""` for default). */
  effort: string;
  /** Optional shell gate command (`""` for none). */
  gateCommand: string;
  /** Stay quiet when nothing needs action (`OCTET_QUIET`). */
  quietIfUnchanged: boolean;
  /** Keep only the latest run thread pinned. */
  singlePin: boolean;
  /** Auto-upgrade target to the newest model in the same family. */
  followModel: boolean;
}

/** The editor's starting point: an automation that exists, or a new one with what new threads start with. */
export function automationForm(
  original: Automation | null,
  starting: { project: string | null; target: Target | null; profile: string | null },
): AutomationForm {
  if (original === null) {
    return {
      name: "",
      prompt: "",
      project: starting.project,
      target: starting.profile === null ? starting.target : null,
      profile: starting.profile,
      permission: "ask",
      isolation: "auto",
      schedule: NEW_SCHEDULE,
      reuseThread: false,
      effort: "",
      gateCommand: "",
      quietIfUnchanged: false,
      singlePin: false,
      followModel: false,
    };
  }
  const profile = original.profile ?? null;
  return {
    name: original.name,
    prompt: original.prompt,
    project: original.project_dir === "" ? null : original.project_dir,
    target: profile === null ? (original.target ?? null) : null,
    profile,
    permission: original.permission ?? "ask",
    isolation: original.isolation ?? "auto",
    schedule: scheduleForm(original.schedule),
    reuseThread: original.reuse_thread === true,
    effort: original.effort ?? "",
    gateCommand: original.gate_command ?? "",
    quietIfUnchanged: original.quiet_if_unchanged === true,
    singlePin: original.single_pin === true,
    followModel: profile === null && original.follow_model === true,
  };
}

/**
 * What is wrong with an automation as filled in, as a sentence; `null` when
 * it can be sent. The same rules as the engine's, which also checks what only
 * it can know (that the folder exists, that the model is one it has).
 */
export function automationProblem(form: AutomationForm): string | null {
  if (form.name.trim() === "") return "Give the automation a name.";
  if (form.prompt.trim() === "") return "Say what it should do.";
  if (form.project === null || form.project.trim() === "") return "Choose the project folder it should work in.";
  return scheduleProblem(form.schedule);
}

/**
 * The automation the engine is given. `original`: the one being changed,
 * whose id, switch and run times are kept; `null` for a new one.
 */
export function automationOf(form: AutomationForm, original: Automation | null): Automation {
  const effort = form.effort.trim();
  const gateCommand = form.gateCommand.trim();
  return {
    ...(original ?? { id: "", enabled: true }),
    name: form.name.trim(),
    prompt: form.prompt.trim(),
    project_dir: (form.project ?? "").trim(),
    target: form.profile === null ? form.target : null,
    profile: form.profile,
    permission: form.permission,
    isolation: form.isolation,
    schedule: scheduleOf(form.schedule),
    reuse_thread: form.reuseThread,
    thread_id: form.reuseThread ? (original?.thread_id ?? null) : null,
    effort: effort === "" ? null : effort,
    gate_command: gateCommand === "" ? null : gateCommand,
    quiet_if_unchanged: form.quietIfUnchanged,
    single_pin: form.singlePin,
    follow_model: form.profile === null && form.target !== null ? form.followModel : false,
  };
}

// ───────────────────────── what the engine sent ─────────────────────────

function scheduleFrom(value: unknown): Schedule | null {
  if (typeof value !== "object" || value === null) return null;
  const given = value as Record<string, unknown>;
  if (given.kind === "every" && typeof given.minutes === "number") return { kind: "every", minutes: given.minutes };
  if (given.kind === "daily" && typeof given.hour === "number" && typeof given.minute === "number") {
    const days = Array.isArray(given.days) ? given.days.filter((day): day is number => typeof day === "number") : [];
    return { kind: "daily", hour: given.hour, minute: given.minute, days: tidyDays(days) };
  }
  if (given.kind === "once" && typeof given.at === "string") return { kind: "once", at: given.at };
  return null;
}

/**
 * The automations of an answer, with what is missing filled in. One whose
 * schedule is of a kind this build does not know is left out rather than
 * shown wrongly.
 */
export function automationsOf(value: unknown): Automation[] {
  if (!Array.isArray(value)) return [];
  const list: Automation[] = [];
  for (const entry of value as unknown[]) {
    if (typeof entry !== "object" || entry === null) continue;
    const given = entry as Partial<Automation>;
    const schedule = scheduleFrom(given.schedule);
    if (typeof given.id !== "string" || schedule === null) continue;
    list.push({
      ...given,
      id: given.id,
      name: typeof given.name === "string" ? given.name : "",
      prompt: typeof given.prompt === "string" ? given.prompt : "",
      project_dir: typeof given.project_dir === "string" ? given.project_dir : "",
      schedule,
      enabled: given.enabled !== false,
    });
  }
  return list;
}

/** How many top-level threads are waiting to be looked at, and which (sub-agents report to their parent). */
export function toLookAt<
  T extends { meta: { id: string; archived: boolean; parent?: string | null; unread?: boolean } },
>(
  threads: Readonly<Record<string, T>>,
  marked: Readonly<Record<string, true>>,
): T[] {
  return Object.values(threads).filter(
    (thread) =>
      !thread.meta.archived &&
      (thread.meta.parent ?? null) === null &&
      (thread.meta.unread === true || marked[thread.meta.id] === true),
  );
}

/** `3 to look at`. */
export function toLookAtWords(count: number): string {
  return `${count} to look at`;
}
