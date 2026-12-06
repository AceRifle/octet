// The AI programs' versions as the page asks the stand-in engine for them:
// asked when the page opens, shown in Settings → Accounts under each
// program's name with an Update button where a newer version is out (waiting,
// with its reason, while the program works in a thread), one notice per
// version when the window opens, and an update that prints its lines and
// ends. Switched off nothing newer is offered; an engine without them is not asked.

import { beforeEach, describe, expect, it, vi } from "vitest";

import { NOTICED_KEY } from "./providerupdates";
import type { Request } from "./types";

vi.setConfig({ testTimeout: 20_000 });

type Store = typeof import("./store");
type Switches = { without: (name: string | null) => void; updateFails: (fails?: boolean) => string };

const tick = (ms = 0) => new Promise<void>((resolve) => setTimeout(resolve, ms));

async function until(what: () => boolean, why: string, most = 8000): Promise<void> {
  for (let waited = 0; waited < most; waited += 20) {
    if (what()) return;
    await tick(20);
  }
  throw new Error(`Waited in vain: ${why}`);
}

/** Every request the page made. */
let asked: Request[];
/** What the window's browser keeps (it outlives a page that is opened again). */
let kept: Map<string, string>;
const switches = () => (globalThis as unknown as { octetMock: Switches }).octetMock;
const versionAsks = () => asked.filter((req) => typeof req === "object" && "provider_versions" in req);
const notices = (store: Store) => store.getState().toasts.filter((entry) => entry.provider !== undefined);

async function open(without: string | null = null): Promise<Store> {
  vi.resetModules();
  await import("./mock");
  const bridge = await import("./bridge");
  const api = await bridge.backend();
  if (without !== null) switches().without(without);
  // (Only this page's: one of an earlier test may still be asking.)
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

/** Settings → Accounts as it is drawn (first paint only). */
async function accountsHtml(store: Store): Promise<string> {
  vi.stubGlobal("self", globalThis);
  store.openSettings("accounts");
  const React = await import("react");
  const { renderToString } = await import("react-dom/server");
  const html = renderToString(React.createElement((await import("../components/SettingsView")).SettingsView));
  return html.replace(/&#x27;/g, "'").replace(/&quot;/g, '"').replace(/&amp;/g, "&");
}

/** Settings → Accounts as a person reads it. */
async function accountsText(store: Store): Promise<string> {
  return (await accountsHtml(store))
    .replace(/<!-- -->/g, "")
    .replace(/<[^>]+>/g, " ")
    .replace(/\s+/g, " ");
}

/** The opening tag of the button whose words are these. */
function buttonOf(html: string, words: string): string {
  const at = html.indexOf(words);
  expect(at, `no "${words}"`).toBeGreaterThan(-1);
  return html.slice(html.lastIndexOf("<button", at), at);
}

beforeEach(() => {
  asked = [];
  kept = new Map();
  vi.stubGlobal("location", { search: "" });
  vi.stubGlobal("window", {});
  vi.stubGlobal("document", { hidden: true });
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => kept.get(key) ?? null,
    setItem: (key: string, value: string) => void kept.set(key, value),
    removeItem: (key: string) => void kept.delete(key),
  });
});

const CLAUDE_WORKS = "Claude Code is working in a thread. Update it when the thread has finished.";

describe("the programs' versions", () => {
  it("are asked when the page opens and shown under each program's name", async () => {
    const store = await open();
    await until(() => store.getState().providerVersions.codex !== undefined, "no versions arrived");
    expect(versionAsks()[0]).toEqual({ provider_versions: {} });
    const shown = await accountsText(store);
    expect(shown).toContain("Claude Code 2.1.326");
    expect(shown).toContain("Update to 2.1.400");
    expect(shown).toContain("Codex 0.169.0");
    expect(shown).toContain("Update to 0.170.0");
    // A program without a version: no line and no button.
    expect(shown.match(/Update to /g)).toHaveLength(2);
    expect(shown).not.toMatch(/Antigravity \d/);
    // Claude Code works in a thread ("Add a dark theme…"): its button waits, and says why.
    expect(store.getState().providerVersions.claude?.in_use).toBe(CLAUDE_WORKS);
    const html = await accountsHtml(store);
    expect(buttonOf(html, "Update to 2.1.400")).toContain("disabled");
    expect(html).toContain(`title="${CLAUDE_WORKS}"`);
    expect(buttonOf(html, "Update to 0.170.0")).not.toContain("disabled");

    // The one question: the command, and for Codex, which has an idle thread, that it is put to rest first.
    const asked = async (provider: string, name: string) => {
      const React = await import("react");
      const { renderToString } = await import("react-dom/server");
      const { UpdateAsk } = await import("../components/SettingsView");
      const version = store.getState().providerVersions[provider]!;
      return renderToString(React.createElement(UpdateAsk, { name, version })).replace(/<[^>]+>/g, " ").replace(/\s+/g, " ");
    };
    expect(store.getState().providerVersions.codex?.idle_threads).toBe(1);
    const codexAsk = await asked("codex", "Codex");
    expect(codexAsk).toContain("This runs: npm install -g @openai/codex@latest");
    expect(codexAsk).toContain("Threads that are idle are put to rest first and wake on your next message.");
    const claudeAsk = await asked("claude", "Claude Code");
    expect(claudeAsk).toContain("This runs: claude update");
    expect(claudeAsk).not.toContain("put to rest");
  });

  it("tells one notice per version when the window opens", async () => {
    const store = await open();
    await until(() => notices(store).length > 0, "no notice was shown");
    await tick(200);
    // One only, though two programs have a newer version: the first of them.
    expect(notices(store)).toHaveLength(1);
    expect(notices(store)[0]).toMatchObject({
      kind: "info",
      title: "Claude Code 2.1.400 is out",
      text: "You have 2.1.326.",
      provider: "claude",
    });
    expect(JSON.parse(kept.get(NOTICED_KEY) ?? "[]")).toEqual(["claude@2.1.400"]);

    // Its "Update" opens Settings → Accounts at that program.
    store.showProviderUpdate("claude");
    expect(store.getState().view).toBe("settings");
    expect(store.getState().settingsTab).toBe("accounts");
    expect(store.getState().accountsAt?.provider).toBe("claude");
    store.dismissToast(notices(store)[0]!.id);
    expect(notices(store)).toHaveLength(0);

    // The window opened again: Claude Code's is not told again; Codex's is, once.
    const again = await open();
    await until(() => notices(again).length > 0, "no notice was shown");
    await tick(200);
    expect(notices(again).map((entry) => entry.title)).toEqual(["Codex 0.170.0 is out"]);
    const third = await open();
    await until(() => third.getState().providerVersions.codex !== undefined, "no versions arrived");
    await tick(200);
    expect(notices(third)).toHaveLength(0);
  });

  it("are not looked for while the switch is off, and no update is offered", async () => {
    const store = await open();
    await until(() => store.getState().providerVersions.codex?.newest === "0.170.0", "no versions arrived");
    await store.changeSettings({ provider_updates: false });
    await until(() => store.getState().providerVersions.codex?.newest === null, "the newest version was still told");
    const shown = await accountsText(store);
    expect(shown).toContain("Claude Code 2.1.326");
    expect(shown).toContain("Codex 0.169.0");
    expect(shown).not.toContain("Update to");
    await store.changeSettings({ provider_updates: true });
    await until(() => store.getState().providerVersions.codex?.newest === "0.170.0", "switched on, nothing was told");
  });

  it("an update prints its lines, ends with the new version, and the version is read again", async () => {
    const store = await open();
    await until(() => store.getState().providerVersions.codex !== undefined, "no versions arrived");
    await store.updateProvider("codex");
    expect(asked).toContainEqual({ provider_update: { provider: "codex" } });
    await until(() => (store.getState().providerUpdates.codex?.lines.length ?? 0) > 0, "nothing was printed");
    expect(store.getState().providerUpdates.codex?.end).toBeNull();
    const during = await accountsText(store);
    expect(during).toContain("Updating Codex…");
    expect(during).toContain("Updating…");
    await until(() => store.getState().providerUpdates.codex?.end !== null, "the update never ended");
    const run = store.getState().providerUpdates.codex!;
    expect(run.lines).toContain("changed 1 package in 3s");
    expect(run.end).toEqual({ ok: true, text: "Updated to 0.170.0." });
    expect(store.getState().providerVersions.codex).toMatchObject({ installed: "0.170.0", busy: false, idle_threads: 0 });
    const shown = await accountsText(store);
    expect(shown).toContain("Codex 0.170.0");
    expect(shown).toContain("Updated to 0.170.0.");
    expect(shown).not.toContain("Update to 0.170.0");
    store.closeProviderUpdate("codex");
    expect(store.getState().providerUpdates.codex).toBeUndefined();
  });

  it("an update that does not work, or is refused, says why in its panel", async () => {
    const store = await open();
    await until(() => store.getState().providerVersions.codex !== undefined, "no versions arrived");
    switches().updateFails(true);
    await store.updateProvider("codex");
    await until(() => store.getState().providerUpdates.codex?.end !== null, "the update never ended");
    expect(store.getState().providerUpdates.codex?.end).toEqual({
      ok: false,
      text: "The update did not work (it ended with code 1). What it printed is above.",
    });
    expect(store.getState().providerUpdates.codex?.lines).toContain("error: could not update Codex");
    expect(store.getState().providerVersions.codex?.installed).toBe("0.169.0");

    // Refused while its program works in a thread, and when it is not installed.
    await store.updateProvider("claude");
    expect(store.getState().providerUpdates.claude?.end).toEqual({ ok: false, text: CLAUDE_WORKS });
    await store.updateProvider("antigravity");
    expect(store.getState().providerUpdates.antigravity?.end).toEqual({
      ok: false,
      text: "Octet has not found that program on this computer.",
    });
  });

  it("are not asked of an engine without them", async () => {
    const store = await open("provider_updates");
    await until(
      () => store.getState().capabilities !== null && !store.getState().capabilities!.includes("provider_updates"),
      "the engine still says it can",
    );
    await tick(300);
    expect(versionAsks()).toHaveLength(0);
    expect(store.getState().providerVersions).toEqual({});
    expect(await accountsText(store)).not.toContain("Claude Code 2.1.326");
  });
});
