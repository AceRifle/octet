// The words and rules of the AI programs' versions in Settings → Accounts:
// the muted version line, the button and its one question, when the notice
// is due (once per version, only while the switch is on), what an update's
// panel keeps, and versions compared number by number as the engine does.

import { describe, expect, it } from "vitest";

import {
  AUTO_UPDATE_PROVIDERS_ABOUT,
  AUTO_UPDATE_PROVIDERS_TITLE,
  autoUpdateProvidersOn,
  behind,
  inOrder,
  newerVersion,
  noticeDue,
  noticeKey,
  noticeText,
  PROVIDER_UPDATES_ABOUT,
  RESTED_FIRST,
  providerUpdatesOn,
  updatable,
  UPDATE_LINES_KEPT,
  UPDATE_STARTED,
  updateLabel,
  updateQuestion,
  versionLine,
  withProgress,
} from "./providerupdates";
import type { ProviderVersion } from "./types";

const claude: ProviderVersion = {
  provider: "claude",
  installed: "2.1.326",
  newest: "2.1.400",
  update: { command: "claude update", kind: "native" },
  busy: false,
};
const codex: ProviderVersion = {
  provider: "codex",
  installed: "0.169.0",
  newest: "0.169.0",
  update: { command: "npm install -g @openai/codex@latest", kind: "npm" },
};

describe("versions", () => {
  it("are compared number by number, as the engine compares them", () => {
    expect(newerVersion("2.1.400", "2.1.99")).toBe(true);
    expect(newerVersion("2.1.99", "2.1.400")).toBe(false);
    expect(newerVersion("0.170.0", "0.169.0")).toBe(true);
    expect(newerVersion("2.2", "2.1.9")).toBe(true);
    expect(newerVersion("v1.0.1", "1.0.0")).toBe(true);
    expect(newerVersion("1.0.0", "1.0.0")).toBe(false);
    expect(newerVersion("1.0", "1.0.0")).toBe(false);
    // A version with text after its numbers is older than the same without.
    expect(newerVersion("1.2.0", "1.2.0-beta.1")).toBe(true);
    expect(newerVersion("1.2.0-beta.1", "1.2.0")).toBe(false);
    // Nothing to compare: never newer.
    expect(newerVersion("latest", "1.0.0")).toBe(false);
    expect(newerVersion("1.0.0", "")).toBe(false);
  });
});

describe("a program in Settings → Accounts", () => {
  it("shows its version in a line of its own, once it is known", () => {
    expect(versionLine("Claude Code", claude)).toBe("Claude Code 2.1.326");
    expect(versionLine("Antigravity", { provider: "antigravity", installed: null })).toBeNull();
    expect(versionLine("Codex", undefined)).toBeNull();
  });

  it("offers an update only when a newer version is out and Octet knows how", () => {
    expect(behind(claude) && updatable(claude)).toBe(true);
    expect(updateLabel(claude)).toBe("Update to 2.1.400");
    expect(behind(codex) || updatable(codex)).toBe(false);
    // Newer, but installed in a way Octet does not update.
    expect(updatable({ ...claude, update: null })).toBe(false);
    expect(behind({ ...claude, update: null })).toBe(true);
    // Not known yet, or the switch is off.
    expect(updatable({ ...claude, newest: null })).toBe(false);
    expect(updatable({ ...claude, installed: null })).toBe(false);
  });

  it("asks once, naming the command that runs", () => {
    expect(updateQuestion("Claude Code", claude)).toEqual({ title: "Update Claude Code?", text: "This runs: claude update", rest: null });
    // Another computer of Connect: the question names it.
    expect(updateQuestion("Claude Code", claude, "Server").title).toBe("Update Claude Code on Server?");
    expect(updateQuestion("Claude Code", claude, null).title).toBe("Update Claude Code?");
    expect(updateQuestion("Claude Code", claude, "  ").title).toBe("Update Claude Code?");
    // Idle threads of it are put to rest first, and the question says so.
    expect(updateQuestion("Claude Code", { ...claude, idle_threads: 2 }).rest).toBe(RESTED_FIRST);
    expect(RESTED_FIRST).toBe("Threads that are idle are put to rest first and wake on your next message.");
    expect(updateQuestion("Claude Code", { ...claude, idle_threads: 0 }).rest).toBeNull();
    expect(updateQuestion("Codex", { ...codex, newest: "0.170.0" }).text).toBe("This runs: npm install -g @openai/codex@latest");
  });
});

describe("the notice of a new version", () => {
  it("is due once per version, for a program Octet can update, while the switch is on", () => {
    expect(noticeDue([codex, claude], [], null)).toBe(claude);
    expect(noticeDue([codex, claude], [], { provider_updates: true })).toBe(claude);
    expect(noticeDue([codex, claude], [], { provider_updates: false })).toBeNull();
    expect(noticeKey(claude)).toBe("claude@2.1.400");
    expect(noticeDue([claude], ["claude@2.1.400"], null)).toBeNull();
    // A newer version still is told again.
    expect(noticeDue([{ ...claude, newest: "2.1.401" }], ["claude@2.1.400"], null)?.newest).toBe("2.1.401");
    expect(noticeDue([{ ...claude, update: null }], [], null)).toBeNull();
  });

  it("says what is out and what is installed", () => {
    expect(noticeText("Claude Code", claude)).toEqual({ title: "Claude Code 2.1.400 is out", text: "You have 2.1.326." });
  });

  it("goes by the providers' order", () => {
    expect(inOrder({ codex, claude }, ["claude", "codex"]).map((version) => version.provider)).toEqual(["claude", "codex"]);
    expect(inOrder({ other: { provider: "other" }, codex }, ["codex"]).map((version) => version.provider)).toEqual(["codex", "other"]);
  });
});

describe("an update's panel", () => {
  it("keeps what was printed in order, and how it ended", () => {
    let run = withProgress(UPDATE_STARTED, { provider: "claude", lines: ["Checking for updates…"] });
    run = withProgress(run, { provider: "claude", lines: ["Installed."] });
    expect(run).toEqual({ lines: ["Checking for updates…", "Installed."], end: null });
    run = withProgress(run, { provider: "claude", lines: [], end: { ok: true, version: "2.1.400", text: "Updated to 2.1.400." } });
    expect(run.end).toEqual({ ok: true, text: "Updated to 2.1.400." });
    // Heard of without the window having asked (another window's update): it starts empty.
    expect(withProgress(undefined, { provider: "codex", end: { text: "The update did not work." } })).toEqual({
      lines: [],
      end: { ok: false, text: "The update did not work." },
    });
  });

  it("keeps the last lines of a long output", () => {
    const many = Array.from({ length: UPDATE_LINES_KEPT + 50 }, (_, at) => `line ${at}`);
    const run = withProgress(UPDATE_STARTED, { provider: "codex", lines: many });
    expect(run.lines).toHaveLength(UPDATE_LINES_KEPT);
    expect(run.lines.at(-1)).toBe(`line ${UPDATE_LINES_KEPT + 49}`);
  });
});

describe("the switch", () => {
  it("is on unless it was switched off, also with an engine from before it", () => {
    expect(providerUpdatesOn(null)).toBe(true);
    expect(providerUpdatesOn({})).toBe(true);
    expect(providerUpdatesOn({ provider_updates: false })).toBe(false);
    expect(PROVIDER_UPDATES_ABOUT).toContain("Octet looks for new versions of the AI programs you use.");
  });

  it("keeps automatic provider updates strictly opt-in", () => {
    expect(autoUpdateProvidersOn(null)).toBe(false);
    expect(autoUpdateProvidersOn({})).toBe(false);
    expect(autoUpdateProvidersOn({ auto_update_providers: false })).toBe(false);
    expect(autoUpdateProvidersOn({ auto_update_providers: true })).toBe(true);
    expect(AUTO_UPDATE_PROVIDERS_TITLE).toBe("Update AI programs automatically after 24 hours");
    expect(AUTO_UPDATE_PROVIDERS_ABOUT).toContain("24 hours");
  });
});
