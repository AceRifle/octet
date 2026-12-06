// Installing a program that is not installed, as the page does it against
// the stand-in engine (capability `provider_install`): Settings → Accounts
// shows "Not installed" with Install in the place of Sign in (or the maker's
// page); Install asks one question, the panel shows the lines as they come,
// and after a good install the row has its version and its Sign in again; a
// failure keeps the panel with Try again; Stop ends it. Another computer of
// Connect (Server) is asked the same way, by its own engine. Without the
// capability nothing of this is drawn or asked.

import { beforeEach, describe, expect, it, vi } from "vitest";

import { openWithOthers, until as untilThere } from "./others.fixture";
import type { Request } from "./types";

vi.setConfig({ testTimeout: 30_000 });

type Store = typeof import("./store");
type Switches = {
  without: (name: string | null) => void;
  installFails: (fails?: boolean) => string;
  notInstalled: (provider?: string) => string;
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
const installs = () => asked.filter((req) => typeof req === "object" && ("provider_install" in req || "provider_install_cancel" in req));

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

/** A screen drawn as text, as a person reads it. */
async function drawn(element: () => Promise<unknown>): Promise<string> {
  vi.stubGlobal("self", globalThis);
  const React = await import("react");
  const { renderToString } = await import("react-dom/server");
  const html = renderToString((await element()) as Parameters<typeof renderToString>[0]);
  void React;
  return html.replace(/&#x27;/g, "'").replace(/&quot;/g, '"').replace(/&amp;/g, "&");
}
const text = (html: string) => html.replace(/<!-- -->/g, "").replace(/<[^>]+>/g, " ").replace(/\s+/g, " ");

/** Settings → Accounts as it is drawn (first paint only). */
async function accountsHtml(store: Store): Promise<string> {
  store.openSettings("accounts");
  return drawn(async () => {
    const React = await import("react");
    return React.createElement((await import("../components/SettingsView")).SettingsView);
  });
}

/** The program's sign-in button: "Sign in", or "Add another" where the sample has an account of it already. */
const SIGN_IN = /\bSign in\b|\bAdd another\b/;

/** The part of Accounts that is one program's (its marked box), as text. */
function programPart(page: string, provider: string): string {
  const at = page.indexOf(`id="setting-program-${provider}"`);
  expect(at, `no ${provider}`).toBeGreaterThan(-1);
  const next = page.indexOf('id="setting-program-', at + 1);
  return text(next === -1 ? page.slice(at) : page.slice(at, next));
}

beforeEach(() => {
  asked = [];
  vi.stubGlobal("location", { search: "" });
  vi.stubGlobal("window", {});
  vi.stubGlobal("document", { hidden: true, getElementById: () => null });
  vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => undefined, removeItem: () => undefined });
});

describe("a program that is not installed on this computer", () => {
  it("shows Not installed and Install in the place of Sign in; Install asks, prints its lines, and ends with the version and Sign in", async () => {
    const store = await open((pretend) => pretend.notInstalled("codex"));
    await until(() => store.getState().providerVersions.codex !== undefined, "no versions arrived");
    expect(store.getState().providerVersions.codex).toMatchObject({ installed: null });

    const before = await accountsHtml(store);
    const codex = programPart(before, "codex");
    expect(codex).toContain("Not installed");
    expect(codex).toContain("Install");
    expect(codex).not.toMatch(SIGN_IN);
    expect(codex).not.toMatch(/Codex \d/);
    // Claude Code is installed: its version and its Sign in, as before.
    expect(programPart(before, "claude")).toContain("2.1.326");
    expect(programPart(before, "claude")).not.toContain("Not installed");

    // The question: the maker's command, where it comes from, where it lands, what else it changes.
    const question = text(
      await drawn(async () => {
        const React = await import("react");
        const { InstallAsk } = await import("../components/ProgramInstall");
        const way = store.getState().providerVersions.codex!.install!;
        return React.createElement(InstallAsk, { provider: "codex", name: "Codex", way, computer: null });
      }),
    );
    expect(question).toContain('powershell -ExecutionPolicy ByPass -c "irm https://chatgpt.com/codex/install.ps1 | iex"');
    expect(question).toContain("It is OpenAI's own installer, fetched from https://chatgpt.com/codex/install.ps1.");
    expect(question).toContain("It lands in %LOCALAPPDATA%\\Programs\\OpenAI\\Codex\\bin and needs no administrator rights.");
    expect(question).toContain("It adds that folder to your user Path.");

    // Yes: only the program's id goes to the engine.
    await store.installProvider("codex");
    expect(installs()).toEqual([{ provider_install: { provider: "codex" } }]);
    await until(() => (store.getState().providerUpdates.codex?.lines.length ?? 0) > 0, "nothing was printed");
    expect(store.getState().providerUpdates.codex).toMatchObject({ end: null, kind: "install" });
    const during = await accountsHtml(store);
    expect(programPart(during, "codex")).toContain("Installing Codex…");
    expect(programPart(during, "codex")).toContain("Stop");
    expect(programPart(during, "codex")).toContain("Downloading Codex...");

    await until(() => store.getState().providerUpdates.codex?.end !== null, "the install never ended");
    expect(store.getState().providerUpdates.codex?.end).toEqual({ ok: true, text: "Installed Codex 0.172.0." });
    expect(store.getState().providerVersions.codex).toMatchObject({ installed: "0.172.0", busy: false });
    const after = programPart(await accountsHtml(store), "codex");
    expect(after).toContain("0.172.0");
    expect(after).toContain("Installed Codex 0.172.0.");
    expect(after).toMatch(SIGN_IN);
    expect(after).not.toContain("Not installed");
    expect(after).not.toContain("Try again");
    store.closeProviderRun("codex");
    expect(store.getState().providerUpdates.codex).toBeUndefined();
  });

  it("installs Antigravity with Google's own installer after the same question, and keeps no version of it", async () => {
    const store = await open((pretend) => pretend.notInstalled("antigravity"));
    await until(() => store.getState().providerVersions.antigravity?.install != null, "no versions arrived");
    // (The last program's part runs on to the page's end: cut at what follows it.)
    const own = (page: string) => programPart(page, "antigravity").split("More programs")[0]!;
    const before = own(await accountsHtml(store));
    expect(before).toContain("Not installed");
    expect(before).not.toMatch(SIGN_IN);

    const question = text(
      await drawn(async () => {
        const React = await import("react");
        const { InstallAsk } = await import("../components/ProgramInstall");
        const way = store.getState().providerVersions.antigravity!.install!;
        return React.createElement(InstallAsk, { provider: "antigravity", name: "Antigravity", way, computer: null });
      }),
    );
    expect(question).toContain("irm https://antigravity.google/cli/install.ps1 | iex");
    expect(question).toContain("It is Google's own installer, fetched from https://antigravity.google/cli/install.ps1.");
    expect(question).toContain("It lands in %LOCALAPPDATA%\\agy\\bin and needs no administrator rights.");
    expect(question).toContain("It adds that folder to PATH in your shell's profile, and removes or updates old agy and antigravity aliases there.");

    await store.installProvider("antigravity");
    expect(installs()).toEqual([{ provider_install: { provider: "antigravity" } }]);
    await until(() => store.getState().providerUpdates.antigravity?.end != null, "the install never ended");
    expect(store.getState().providerUpdates.antigravity?.end).toEqual({ ok: true, text: "Installed Antigravity 1.5.17." });
    expect(store.getState().providerUpdates.antigravity?.lines).toContain("✓ Download complete and checksum verified.");
    // It updates itself: installed, with no version kept and no update offered.
    expect(store.getState().providerVersions.antigravity).toMatchObject({ installed: null, install: null, update: null, busy: false });
    const after = own(await accountsHtml(store));
    expect(after).not.toContain("Not installed");
    expect(after).toMatch(SIGN_IN);
  });

  it("keeps a failure in the panel with Try again, which asks again; Stop ends one that runs", async () => {
    const store = await open((pretend) => {
      pretend.notInstalled("claude");
      pretend.installFails(true);
    });
    await until(() => store.getState().providerVersions.claude?.install != null, "no versions arrived");
    await store.installProvider("claude");
    await until(() => store.getState().providerUpdates.claude?.end != null, "the install never ended");
    expect(store.getState().providerUpdates.claude?.end).toEqual({
      ok: false,
      text: "The install did not work (it ended with code 1). What it printed is above.",
    });
    expect(store.getState().providerUpdates.claude?.lines).toContain("error: the download was cut off");
    const failed = programPart(await accountsHtml(store), "claude");
    expect(failed).toContain("Not installed");
    expect(failed).toContain("Try again");
    expect(failed).toContain("The install did not work");

    // Try again asks again; Stop ends it, and its end says so.
    expect(await store.installProvider("claude")).toBeNull();
    expect(installs()).toHaveLength(2);
    await until(() => (store.getState().providerUpdates.claude?.lines.length ?? 0) > 0, "nothing was printed");
    await store.stopProviderInstall("claude");
    expect(installs().at(-1)).toEqual({ provider_install_cancel: { provider: "claude" } });
    await until(() => store.getState().providerUpdates.claude?.end != null, "the stop never ended it");
    expect(store.getState().providerUpdates.claude?.end).toEqual({ ok: false, text: "The install was stopped, with everything it started." });
    expect(store.getState().providerVersions.claude).toMatchObject({ installed: null, busy: false });
  });

  it("gives a refusal back to the question, with nothing left in the row: one that is installed already", async () => {
    const store = await open();
    await until(() => store.getState().providerVersions.claude !== undefined, "no versions arrived");
    expect(await store.installProvider("claude")).toBe("Claude Code is installed already.");
    expect(store.getState().providerUpdates.claude).toBeUndefined();
  });

  it("links the maker's page for one Octet does not install, and keeps its Sign in", async () => {
    const store = await open();
    await until(() => store.getState().providerVersions.kimi !== undefined, "no versions arrived");
    const shown = await drawn(async () => {
      const React = await import("react");
      const { NotInstalled } = await import("../components/ProgramInstall");
      const { installRow } = await import("./providerinstall");
      return React.createElement(NotInstalled, { row: installRow(store.getState().providerVersions.kimi, undefined) });
    });
    expect(text(shown)).toContain("Not installed How to install");
    expect(await store.installProvider("kimi")).toBe("Octet does not install Kimi Code itself. Install it from https://moonshotai.github.io/kimi-code/en/guides/getting-started.html");
  });

  it("is told by the model picker, whose Install… opens Settings → Accounts at the program, marked", async () => {
    const store = await open((pretend) => pretend.notInstalled("codex"));
    await until(() => store.getState().providerVersions.codex?.install != null, "no versions arrived");
    const { notInstalledIds } = await import("./providerinstall");
    expect(notInstalledIds(store.getState().providerVersions)).toEqual(["codex", "kimi"]);
    store.showProviderInstall("codex");
    expect(store.getState()).toMatchObject({ view: "settings", settingsTab: "accounts", settingsMark: { target: "setting-program-codex" } });
    const page = await accountsHtml(store);
    expect(page).toContain('id="setting-program-codex"');
    // A program that is not installed is found by the search of Settings with "install".
    const { settingsIndex, searchSettings } = await import("./settingssearch");
    const { searchDetail } = await import("./providerinstall");
    const index = settingsIndex({
      offered: () => true,
      shown: () => true,
      atComputer: true,
      say: (words) => words,
      things: { programs: [{ id: "codex", name: "Codex", detail: searchDetail(store.getState().providerVersions.codex!) }] },
    });
    expect(searchSettings("install", index).flatMap((group) => group.hits).map((hit) => hit.key)).toContain("program:codex");
  });
});

describe("an engine without provider_install", () => {
  it("lists no program that is not installed, and nothing of installing is drawn", async () => {
    const store = await open((pretend) => {
      pretend.without("provider_install");
      pretend.notInstalled("codex");
    });
    await until(() => store.getState().providerVersions.claude !== undefined, "no versions arrived");
    await tick(200);
    expect(store.getState().providerVersions.codex).toBeUndefined();
    expect(store.getState().providerVersions.kimi).toBeUndefined();
    const shown = await accountsHtml(store);
    expect(text(shown)).not.toContain("Not installed");
    expect(programPart(shown, "codex")).toMatch(SIGN_IN);
    expect(await store.installProvider("codex")).toBe("Octet cannot install programs on this computer.");
    expect(installs()).toEqual([]);
    expect(store.getState().providerUpdates.codex).toBeUndefined();
  });
});

describe("another computer of Connect", () => {
  it("is asked for its programs, and its Codex is installed there by its own engine", async () => {
    const { store, mock, asked: there } = await openWithOthers();
    expect(store.installsOn(store.getState(), mock.MOCK_SERVER)).toBe(true);
    await store.loadProgramsThere(mock.MOCK_SERVER);
    const versions = () => store.getState().programsThere[mock.MOCK_SERVER]?.versions;
    expect(versions()?.codex).toMatchObject({ installed: null, install: { from: "https://chatgpt.com/codex/install.sh", lands: "~/.local/bin" } });
    expect(versions()?.claude?.installed).toBe("2.1.320");
    // This computer's own are not touched.
    expect(store.getState().providerVersions.codex?.installed).toBe("0.169.0");

    await store.installProvider("codex", mock.MOCK_SERVER);
    expect(there.filter((entry) => typeof entry.req === "object" && "provider_install" in entry.req)).toEqual([
      { req: { provider_install: { provider: "codex" } }, machine: mock.MOCK_SERVER },
    ]);
    await untilThere(() => store.getState().programsThere[mock.MOCK_SERVER]?.runs.codex?.end != null, "the install there never ended", 10_000);
    expect(store.getState().programsThere[mock.MOCK_SERVER]?.runs.codex).toMatchObject({ end: { ok: true, text: "Installed Codex 0.172.0." }, kind: "install" });
    expect(versions()?.codex?.installed).toBe("0.172.0");
    expect(store.getState().providerUpdates.codex).toBeUndefined();
    store.closeProviderRun("codex", mock.MOCK_SERVER);
    expect(store.getState().programsThere[mock.MOCK_SERVER]?.runs.codex).toBeUndefined();
  });

  it("names the computer in the question, and shows nothing of it to a device that may only look", async () => {
    const { store, mock } = await openWithOthers();
    const { installQuestion } = await import("./providerinstall");
    await store.loadProgramsThere(mock.MOCK_SERVER);
    const way = store.getState().programsThere[mock.MOCK_SERVER]!.versions.codex!.install!;
    expect(installQuestion("codex", "Codex", way, "Server").title).toBe("Install Codex on Server?");
    (globalThis as unknown as { octetMock: { rights: (to: "look") => string } }).octetMock.rights("look");
    await untilThere(() => store.getState().connect?.rights === "look", "the rights never changed");
    expect(store.installsOn(store.getState(), mock.MOCK_SERVER)).toBe(false);
  });
});
