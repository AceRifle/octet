// The install's two halves joined, worked out without a screen: what the
// question does with the engine's answer to the yes (it runs; a refusal said
// quietly; a stop), what a sign-in finds when the program is missing on the
// computer it is for, and another computer's programs as Settings → Connect
// lists them (with their versions, for an update there).

import { describe, expect, it } from "vitest";

import {
  afterYes,
  fetchingWords,
  missingForSignIn,
  missingWords,
  programsThereRows,
  STOPPED_WHILE_FETCHING,
} from "./providerinstall";
import type { ProviderVersion } from "./types";

const CODEX_WAY = {
  command: "curl -fsSL https://chatgpt.com/codex/install.sh | sh",
  from: "https://chatgpt.com/codex/install.sh",
  lands: "~/.local/bin",
};
const missingCodex: ProviderVersion = { provider: "codex", installed: null, install: CODEX_WAY };
const missingKimi: ProviderVersion = { provider: "kimi", installed: null, page: "https://moonshotai.github.io/kimi-code/en/guides/getting-started.html" };
const claude: ProviderVersion = { provider: "claude", installed: "2.1.320", newest: "2.1.400", update: { command: "claude update", kind: "native" } };
const unread: ProviderVersion = { provider: "antigravity", installed: null, newest: null, update: null };

describe("the question after the yes", () => {
  it("says what it waits for while the maker's installer is fetched", () => {
    expect(fetchingWords("codex", "Codex", CODEX_WAY)).toBe("Fetching OpenAI's installer from https://chatgpt.com/codex/install.sh…");
    expect(fetchingWords("claude", "Claude Code", { ...CODEX_WAY, from: "https://claude.ai/install.sh" })).toBe(
      "Fetching Anthropic's installer from https://claude.ai/install.sh…",
    );
  });

  it("closes once it runs, says a refusal where it is, and closes without a word after a stop", () => {
    expect(afterYes(null, false)).toEqual({ close: true, said: null });
    const fetchFailed = "Octet could not fetch Codex's installer from https://chatgpt.com/codex/install.sh: it did not answer.";
    expect(afterYes(fetchFailed, false)).toEqual({ close: false, said: fetchFailed });
    expect(afterYes("Codex is being installed already.", false)).toEqual({ close: false, said: "Codex is being installed already." });
    expect(afterYes("Claude Code is being updated. Try again when that has finished.", false).said).toBe(
      "Claude Code is being updated. Try again when that has finished.",
    );
    // The person pressed Stop while it was fetched: the engine's "stopped" needs no words.
    expect(afterYes(STOPPED_WHILE_FETCHING, true)).toEqual({ close: true, said: null });
    expect(afterYes(STOPPED_WHILE_FETCHING, false)).toEqual({ close: true, said: null });
    // A refusal that came although Stop was pressed (it was refused first): also nothing to say.
    expect(afterYes(fetchFailed, true)).toEqual({ close: true, said: null });
  });
});

describe("a sign-in for a program that is missing", () => {
  it("goes on as before for a program that is there, or of which nothing is known", () => {
    expect(missingForSignIn(claude)).toBeNull();
    expect(missingForSignIn(unread)).toBeNull();
    expect(missingForSignIn(undefined)).toBeNull();
  });

  it("offers the install, or the maker's page, instead", () => {
    expect(missingForSignIn(missingCodex)).toEqual({ kind: "install", way: CODEX_WAY, running: false });
    expect(missingForSignIn(missingKimi)).toEqual({ kind: "page", page: missingKimi.page });
    // One that is being installed already: still missing (the question then says it is under way).
    expect(missingForSignIn({ ...missingCodex, busy: true })).toMatchObject({ kind: "install", running: true });
  });

  it("says so above the question, or as the title of the maker's page", () => {
    expect(missingWords("Codex", null, { kind: "install", way: CODEX_WAY, running: false })).toEqual({
      title: null,
      lead: "Codex is not installed on this computer, and signing in needs it. Install it first, then sign in.",
    });
    expect(missingWords("Codex", "Server", { kind: "install", way: CODEX_WAY, running: false }).lead).toBe(
      "Codex is not installed on Server, and signing in needs it. Install it first, then sign in.",
    );
    expect(missingWords("Kimi Code", "Server", { kind: "page", page: "x" })).toEqual({
      title: "Kimi Code is not installed on Server",
      lead: "Signing in needs it. Octet does not install Kimi Code itself: its maker's page says how.",
    });
  });
});

describe("another computer's programs", () => {
  const programs = [
    { id: "claude", name: "Claude Code" },
    { id: "codex", name: "Codex" },
    { id: "antigravity", name: "Antigravity" },
    { id: "kimi", name: "Kimi Code" },
    { id: "grok", name: "Grok" },
  ];

  it("lists the installed ones with their version and the ones Octet can install there, in order", () => {
    expect(programsThereRows(programs, { claude, codex: missingCodex, antigravity: unread, kimi: missingKimi }, {})).toEqual([
      { kind: "version", id: "claude", name: "Claude Code", installed: "2.1.320" },
      { kind: "install", id: "codex", name: "Codex" },
    ]);
  });

  it("keeps one whose panel is open, and lists nothing before the engine has said", () => {
    const installed = { ...missingCodex, installed: "0.172.0", install: null };
    expect(programsThereRows(programs, { codex: installed }, { codex: { lines: [], end: { ok: true, text: "Installed Codex 0.172.0." }, kind: "install" } })).toEqual([
      { kind: "version", id: "codex", name: "Codex", installed: "0.172.0" },
    ]);
    // A panel open for a program the list has dropped: it stays until it is closed.
    expect(programsThereRows(programs, {}, { grok: { lines: [], end: null, kind: "install" } })).toEqual([{ kind: "install", id: "grok", name: "Grok" }]);
    expect(programsThereRows(programs, {}, {})).toEqual([]);
  });
});
