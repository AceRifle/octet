// A program that is not installed, worked out without a screen: the row's
// state, the question's sentences, the panel's words, the picker's notice and
// what the search of Settings says of it.

import { describe, expect, it } from "vitest";

import { pickerColumn, pickerNotices, type PickerInput } from "./picker";
import {
  HOW_TO_INSTALL,
  INSTALL_STARTED,
  installQuestion,
  installRow,
  logLabel,
  makerOf,
  NOT_INSTALLED,
  notInstalled,
  notInstalledIds,
  offersStop,
  offersTryAgain,
  pickerInstallNotice,
  runningWords,
  searchDetail,
  whereWords,
} from "./providerinstall";
import { withProgress, UPDATE_STARTED } from "./providerupdates";
import type { ProviderVersion } from "./types";

const CODEX_WAY = {
  command: "curl -fsSL https://chatgpt.com/codex/install.sh | sh",
  from: "https://chatgpt.com/codex/install.sh",
  lands: "~/.local/bin",
  changes: "It adds ~/.local/bin to your shell's profile.",
};
const missingCodex: ProviderVersion = { provider: "codex", installed: null, install: CODEX_WAY };
const missingCursor: ProviderVersion = { provider: "cursor", installed: null, page: "https://cursor.com/docs/cli/installation" };
const claude: ProviderVersion = { provider: "claude", installed: "2.1.326", newest: "2.1.400", update: { command: "claude update", kind: "native" } };
// An engine that could not read a version, and says nothing of installing it.
const unread: ProviderVersion = { provider: "antigravity", installed: null, newest: null, update: null };

describe("a program's row", () => {
  it("is as it was for a program that is installed, or that the engine says nothing of installing", () => {
    expect(notInstalled(claude)).toBe(false);
    expect(notInstalled(unread)).toBe(false);
    expect(notInstalled(undefined)).toBe(false);
    expect(installRow(claude, undefined)).toEqual({ kind: "none" });
    expect(installRow(unread, undefined)).toEqual({ kind: "none" });
    expect(installRow(undefined, undefined)).toEqual({ kind: "none" });
  });

  it("offers Install for one Octet can install, busy while it runs", () => {
    expect(notInstalled(missingCodex)).toBe(true);
    expect(installRow(missingCodex, undefined)).toEqual({ kind: "install", way: CODEX_WAY, running: false });
    expect(installRow(missingCodex, INSTALL_STARTED)).toMatchObject({ kind: "install", running: true });
    expect(installRow({ ...missingCodex, busy: true }, undefined)).toMatchObject({ kind: "install", running: true });
    // Ended (and failed): it can be asked again.
    expect(installRow(missingCodex, { ...INSTALL_STARTED, end: { ok: false, text: "No." } })).toMatchObject({ running: false });
  });

  it("links the maker's page for one Octet does not install", () => {
    expect(notInstalled(missingCursor)).toBe(true);
    expect(installRow(missingCursor, undefined)).toEqual({ kind: "page", page: "https://cursor.com/docs/cli/installation" });
  });
});

describe("the question before an install", () => {
  it("names the program and the computer, and says the maker's command, where it comes from and where it lands", () => {
    expect(installQuestion("codex", "Codex", CODEX_WAY, null)).toEqual({
      title: "Install Codex on this computer?",
      command: "curl -fsSL https://chatgpt.com/codex/install.sh | sh",
      from: "It is OpenAI's own installer, fetched from https://chatgpt.com/codex/install.sh.",
      lands: "It lands in ~/.local/bin and needs no administrator rights.",
      changes: "It adds ~/.local/bin to your shell's profile.",
    });
    const claudeWay = { command: "irm https://claude.ai/install.ps1 | iex", from: "https://claude.ai/install.ps1", lands: "%USERPROFILE%\\.local\\bin" };
    const asked = installQuestion("claude", "Claude Code", claudeWay, "Server");
    expect(asked.title).toBe("Install Claude Code on Server?");
    expect(asked.from).toBe("It is Anthropic's own installer, fetched from https://claude.ai/install.ps1.");
    // Nothing else changed: no sentence.
    expect(asked.changes).toBeNull();
    expect(installQuestion("claude", "Claude Code", { ...claudeWay, changes: "  " }, null).changes).toBeNull();
  });

  it("calls the computer by its name, or this computer", () => {
    expect(whereWords(null)).toBe("this computer");
    expect(whereWords("")).toBe("this computer");
    expect(whereWords("Server")).toBe("Server");
    expect(makerOf("claude", "Claude Code")).toBe("Anthropic");
    expect(makerOf("codex", "Codex")).toBe("OpenAI");
    expect(makerOf("antigravity", "Antigravity")).toBe("Google");
    expect(makerOf("kimi", "Kimi Code")).toBe("Kimi Code");
  });
});

describe("the panel", () => {
  it("says an install as an install, and an update as before", () => {
    expect(runningWords("install", "Codex")).toBe("Installing Codex…");
    expect(runningWords(undefined, "Codex")).toBe("Updating Codex…");
    expect(logLabel("install", "Codex")).toBe("What installing Codex printed");
    expect(logLabel("update", "Codex")).toBe("What updating Codex printed");
  });

  it("keeps an install an install as its lines and its end come, and an update without a kind", () => {
    const going = withProgress(INSTALL_STARTED, { provider: "codex", lines: ["Downloading Codex..."] });
    expect(going).toEqual({ lines: ["Downloading Codex..."], end: null, kind: "install" });
    const ended = withProgress(going, { provider: "codex", end: { ok: true, version: "0.172.0", text: "Installed Codex 0.172.0." } });
    expect(ended).toEqual({ lines: ["Downloading Codex..."], end: { ok: true, text: "Installed Codex 0.172.0." }, kind: "install" });
    expect(withProgress(UPDATE_STARTED, { provider: "codex", lines: ["x"] })).toEqual({ lines: ["x"], end: null });
  });

  it("offers Stop while an install runs, and Try again after one that failed; neither for an update", () => {
    const failed = { ...INSTALL_STARTED, end: { ok: false, text: "No." } };
    expect(offersStop(INSTALL_STARTED)).toBe(true);
    expect(offersTryAgain(INSTALL_STARTED)).toBe(false);
    expect(offersStop(failed)).toBe(false);
    expect(offersTryAgain(failed)).toBe(true);
    expect(offersTryAgain({ ...INSTALL_STARTED, end: { ok: true, text: "Installed." } })).toBe(false);
    expect(offersStop(UPDATE_STARTED)).toBe(false);
    expect(offersTryAgain({ ...UPDATE_STARTED, end: { ok: false, text: "No." } })).toBe(false);
    expect(offersStop(undefined)).toBe(false);
  });
});

describe("the model picker's notice", () => {
  const input = (notInstalledHere: readonly string[] | undefined, machine: string | null = null): PickerInput => ({
    catalog: [],
    accounts: [],
    profiles: [],
    programs: [
      { id: "claude", name: "Claude Code", several_accounts: true },
      { id: "codex", name: "Codex", several_accounts: true },
    ],
    machine,
    notInstalled: notInstalledHere,
    target: null,
    profile: null,
    account: null,
  });
  const noticeOf = (given: PickerInput, provider: string) => {
    const column = pickerColumn(given);
    const entry = column.find((candidate) => candidate.kind === "provider" && candidate.provider === provider)!;
    return pickerNotices(given, column, entry.key);
  };

  it("says a program is not installed and offers Install…, which opens Settings → Accounts at it", () => {
    expect(pickerInstallNotice("Codex")).toEqual({ text: "Codex is not installed on this computer.", label: "Install…" });
    expect(noticeOf(input(["codex"]), "codex")).toEqual([
      { text: "Codex is not installed on this computer.", action: { kind: "install", provider: "codex", label: "Install…" } },
    ]);
    // One that is installed but not signed in is set up as before.
    expect(noticeOf(input(["codex"]), "claude")).toEqual([
      { text: "Claude Code is not signed in on this computer.", action: { kind: "sign_in", provider: "claude", label: "Set up Claude Code" } },
    ]);
    // Without the engine's word (an engine from before): as before.
    expect(noticeOf(input(undefined), "codex")[0]!.action).toMatchObject({ kind: "sign_in" });
    // An account of it signed in from before does not hide that the program is missing.
    const signedIn: PickerInput = {
      ...input(["codex"]),
      catalog: [{ provider: "codex", name: "Codex", models: [] }],
      accounts: [
        { id: "c1", provider: "codex", kind: "subscription", label: "ChatGPT", identity: null, usage: [], exhausted_until: null, paused: false, created_at: "2026-01-01T00:00:00Z" },
      ],
    };
    expect(noticeOf(signedIn, "codex")[0]).toEqual({ text: "Codex is not installed on this computer.", action: { kind: "install", provider: "codex", label: "Install…" } });
    // Another computer's programs are not this computer's: no notice of this one.
    const there: PickerInput = { ...signedIn, machine: "m-server" };
    expect(noticeOf(there, "codex").map((notice) => notice.action?.kind)).not.toContain("install");
    // Its entry says why it is not ready.
    expect(pickerColumn(input(["codex"])).find((entry) => entry.kind === "provider" && entry.provider === "codex")).toMatchObject({
      label: "Codex: Not ready. Not installed.",
    });
    expect(pickerColumn(input([])).find((entry) => entry.kind === "provider" && entry.provider === "codex")).toMatchObject({
      label: "Codex: Not ready. Not signed in.",
    });
  });

  it("knows which programs are not installed from the versions", () => {
    expect(notInstalledIds({ claude, codex: missingCodex, cursor: missingCursor, antigravity: unread })).toEqual(["codex", "cursor"]);
  });
});

describe("the search of Settings", () => {
  it("says of a program that is not installed what can be done, so that install finds it", () => {
    expect(searchDetail(missingCodex)).toBe(`${NOT_INSTALLED}. Install it from here.`);
    expect(searchDetail(missingCursor)).toBe(`${NOT_INSTALLED}. ${HOW_TO_INSTALL}.`);
  });
});
