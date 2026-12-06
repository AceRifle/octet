// The install as the engine answers it (i1-notes.md), and a sign-in for a
// program that is missing, as the page does them against the stand-in engine:
// - after the yes the engine fetches and checks the maker's installer before
//   it answers; meanwhile the row says it is under way, and the question waits
//   with Stop;
// - a refusal (a fetch that failed, one under way) comes back to the question
//   as one quiet sentence, and nothing of it is left in the row;
// - a stop while it is fetched ends it without a word;
// - a sign-in started for a program that is not installed on the computer it
//   is for (this one, the phone's stand-in, another of Connect) puts the
//   install question (or the maker's page) on screen instead.

import { beforeEach, describe, expect, it, vi } from "vitest";

import { openWithOthers, switches as othersSwitches, until as untilThere } from "./others.fixture";
import type { Request } from "./types";

vi.setConfig({ testTimeout: 30_000 });

type Store = typeof import("./store");
type Switches = {
  notInstalled: (provider?: string) => string;
  fetchFails: (fails?: boolean) => string;
};

const tick = (ms = 0) => new Promise<void>((resolve) => setTimeout(resolve, ms));

async function until(what: () => boolean, why: string, most = 10_000): Promise<void> {
  for (let waited = 0; waited < most; waited += 20) {
    if (what()) return;
    await tick(20);
  }
  throw new Error(`Waited in vain: ${why}`);
}

/** Every request the page made. */
let asked: Request[];
const switches = () => (globalThis as unknown as { octetMock: Switches }).octetMock;
const kinds = () => asked.map((req) => (typeof req === "string" ? req : Object.keys(req)[0]!));

async function open(before: (pretend: Switches) => void = () => undefined): Promise<Store> {
  vi.resetModules();
  await import("./mock");
  const bridge = await import("./bridge");
  const api = await bridge.backend();
  before(switches());
  const mine: Request[] = [];
  asked = mine;
  const request = api.request.bind(api);
  api.request = (req, machine) => {
    mine.push(req);
    return request(req, machine);
  };
  const store = await import("./store");
  await store.start();
  await until(() => store.getState().phase === "ready", "the page never was ready");
  return store;
}

/** The install question as it is drawn (first paint), as text. */
async function question(): Promise<string> {
  vi.stubGlobal("self", globalThis);
  vi.stubGlobal("HTMLElement", class {});
  const React = await import("react");
  const { renderToString } = await import("react-dom/server");
  const { InstallDialog } = await import("../components/ProgramInstall");
  const html = renderToString(React.createElement(InstallDialog));
  return html
    .replace(/&#x27;/g, "'")
    .replace(/&quot;/g, '"')
    .replace(/&amp;/g, "&")
    .replace(/<!-- -->/g, "")
    .replace(/<[^>]+>/g, " ")
    .replace(/\s+/g, " ");
}

beforeEach(() => {
  asked = [];
  vi.stubGlobal("location", { search: "" });
  vi.stubGlobal("window", {});
  vi.stubGlobal("document", { hidden: true, getElementById: () => null });
  vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => undefined, removeItem: () => undefined });
});

describe("the yes, as the engine answers it", () => {
  it("is under way while the installer is fetched, and runs once the engine answers", async () => {
    const store = await open((pretend) => pretend.notInstalled("codex"));
    await until(() => store.getState().providerVersions.codex?.install != null, "no versions arrived");
    const answer = store.installProvider("codex");
    // At once: the row's panel says it is under way (Installing…, with Stop).
    expect(store.getState().providerUpdates.codex).toEqual({ lines: [], end: null, kind: "install" });
    await until(() => store.getState().providerVersions.codex?.busy === true, "the engine never said it is busy");
    expect(await answer).toBeNull();
    await until(() => store.getState().providerUpdates.codex?.end != null, "the install never ended");
    expect(store.getState().providerUpdates.codex?.end).toEqual({ ok: true, text: "Installed Codex 0.172.0." });
  });

  it("gives a fetch that failed back to the question, quietly, and leaves nothing in the row", async () => {
    const store = await open((pretend) => {
      pretend.notInstalled("codex");
      pretend.fetchFails(true);
    });
    await until(() => store.getState().providerVersions.codex?.install != null, "no versions arrived");
    store.askInstall("codex");
    const refusal = await store.installProvider("codex");
    expect(refusal).toBe("Octet could not fetch Codex's installer from https://chatgpt.com/codex/install.ps1: it did not answer.");
    expect(store.getState().providerUpdates.codex).toBeUndefined();
    await until(() => store.getState().providerVersions.codex?.busy === false, "it stayed busy");
    const { afterYes } = await import("./providerinstall");
    expect(afterYes(refusal, false)).toEqual({ close: false, said: refusal });
    // The question is still there to say it (and to try again).
    expect(store.getState().installAsk).toEqual({ provider: "codex", machine: null, signIn: false });
    // Try again: this time it is fetched.
    expect(await store.installProvider("codex")).toBeNull();
  });

  it("says one under way as such, where the question was", async () => {
    const store = await open((pretend) => pretend.notInstalled("claude"));
    await until(() => store.getState().providerVersions.claude?.install != null, "no versions arrived");
    const first = store.installProvider("claude");
    await until(() => store.getState().providerVersions.claude?.busy === true, "the first never got under way");
    expect(await store.installProvider("claude")).toBe("Claude Code is being installed already.");
    // The first one's panel is not taken away by the second's refusal.
    expect(store.getState().providerUpdates.claude).toMatchObject({ end: null, kind: "install" });
    expect(await first).toBeNull();
  });

  it("ends without a word when Stop is pressed while the installer is fetched", async () => {
    const store = await open((pretend) => pretend.notInstalled("codex"));
    await until(() => store.getState().providerVersions.codex?.install != null, "no versions arrived");
    const answer = store.installProvider("codex");
    await tick(100);
    await store.stopProviderInstall("codex");
    const refusal = await answer;
    expect(refusal).toBe("The install was stopped.");
    const { afterYes } = await import("./providerinstall");
    expect(afterYes(refusal, true)).toEqual({ close: true, said: null });
    expect(store.getState().providerUpdates.codex).toBeUndefined();
    await until(() => store.getState().providerVersions.codex?.busy === false, "it stayed busy");
    expect(kinds().filter((kind) => kind.startsWith("provider_install"))).toEqual(["provider_install", "provider_install_cancel"]);
  });

  it("draws the question with the maker's command, and Install", async () => {
    const store = await open((pretend) => pretend.notInstalled("codex"));
    await until(() => store.getState().providerVersions.codex?.install != null, "no versions arrived");
    store.askInstall("codex");
    const shown = await question();
    expect(shown).toContain("Install Codex on this computer?");
    expect(shown).toContain('powershell -ExecutionPolicy ByPass -c "irm https://chatgpt.com/codex/install.ps1 | iex"');
    expect(shown).toContain("It is OpenAI's own installer, fetched from https://chatgpt.com/codex/install.ps1.");
    expect(shown).toContain("Cancel");
    expect(shown).toContain("Install");
    expect(shown).not.toContain("signing in needs it");
    store.closeInstallAsk();
    expect(await question()).toBe("");
  });
});

describe("a sign-in for a program that is not installed", () => {
  it("on this computer: the install question comes instead, saying why, and no sign-in starts", async () => {
    const store = await open((pretend) => pretend.notInstalled("codex"));
    await until(() => store.getState().providerVersions.codex?.install != null, "no versions arrived");
    await store.signIn("codex");
    expect(store.getState().installAsk).toEqual({ provider: "codex", machine: null, signIn: true });
    expect(store.getState().signIn).toBeNull();
    expect(kinds()).not.toContain("sign_in_start");
    expect(kinds()).not.toContain("sign_in_terminal");
    const shown = await question();
    expect(shown).toContain("Codex is not installed on this computer, and signing in needs it. Install it first, then sign in.");
    expect(shown).toContain("Install Codex on this computer?");
  });

  it("for a program Octet does not install: its maker's page instead", async () => {
    const store = await open();
    await until(() => store.getState().providerVersions.kimi?.page != null, "no versions arrived");
    await store.signIn("kimi");
    expect(store.getState().installAsk).toEqual({ provider: "kimi", machine: null, signIn: true });
    const shown = await question();
    expect(shown).toContain("Kimi Code is not installed on this computer");
    expect(shown).toContain("Signing in needs it. Octet does not install Kimi Code itself: its maker's page says how.");
    expect(shown).toContain("How to install");
    expect(shown).not.toContain("Install Kimi Code on");
  });

  it("for a program that is there: signs in as before", async () => {
    const store = await open();
    await until(() => store.getState().providerVersions.claude !== undefined, "no versions arrived");
    await store.signIn("claude");
    expect(store.getState().installAsk).toBeNull();
    expect(store.getState().signIn).not.toBeNull();
    store.cancelSignIn();
  });

  it("on another computer of Connect: its list is asked for, and the question names it", async () => {
    const { store, mock, asked: there } = await openWithOthers();
    await store.signIn("codex", true, { machine: mock.MOCK_SERVER });
    expect(store.getState().installAsk).toEqual({ provider: "codex", machine: mock.MOCK_SERVER, signIn: true });
    expect(there.filter((entry) => entry.machine === mock.MOCK_SERVER).map((entry) => (typeof entry.req === "string" ? entry.req : Object.keys(entry.req)[0]))).toContain(
      "provider_versions",
    );
    expect(there.some((entry) => typeof entry.req === "object" && "sign_in_start" in entry.req)).toBe(false);
    vi.stubGlobal("self", globalThis);
  vi.stubGlobal("HTMLElement", class {});
    const React = await import("react");
    const { renderToString } = await import("react-dom/server");
    const { InstallDialog } = await import("../components/ProgramInstall");
    const shown = renderToString(React.createElement(InstallDialog)).replace(/<!-- -->/g, "").replace(/<[^>]+>/g, " ").replace(/\s+/g, " ");
    expect(shown).toContain("Codex is not installed on Server, and signing in needs it.");
    expect(shown).toContain("Install Codex on Server?");
    expect(shown).toContain("curl -fsSL https://chatgpt.com/codex/install.sh | sh");
    // A program that is there signs in there as before.
    store.closeInstallAsk();
    await store.signIn("claude", true, { machine: mock.MOCK_SERVER });
    expect(store.getState().installAsk).toBeNull();
    await untilThere(() => there.some((entry) => typeof entry.req === "object" && "sign_in_start" in entry.req), "the sign-in there never started");
    store.cancelSignIn();
  });

  it("from a device that may only look: nothing is asked of that computer's programs", async () => {
    const { store, mock, asked: there } = await openWithOthers();
    othersSwitches().rights("look");
    await untilThere(() => store.getState().connect?.rights === "look", "the rights never changed");
    await store.signIn("codex", true, { machine: mock.MOCK_SERVER });
    expect(store.getState().installAsk).toBeNull();
    expect(there.some((entry) => entry.machine === mock.MOCK_SERVER && typeof entry.req === "object" && "provider_versions" in entry.req)).toBe(false);
    store.cancelSignIn();
  });
});
