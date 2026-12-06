// This computer's secrets (capability `secrets`), as the page does it against
// the stand-in engine and the stand-in window program: the tab offered or not
// by capability; the rows and the lock's line; Add (with and without the
// passphrase step), Replace the value…, Change…, Remove (asked); Unlock wrong
// then right; Lock now; the passphrase set, changed and removed (asked; not
// where it is required); the engine's refusals as they come; another device
// (the commands shown, no value field anywhere); a device that may only look;
// the question a use raises, allowed and denied, and not answerable when only
// looking; and the "Ran with …" line. Every value and passphrase here is made
// up and says so, and none of them is in a request the engine was sent, the
// store, a notice or the console.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Asked } from "./confirm";
import { openPhone } from "./phone.fixture";
import {
  KEEPS_PASSPHRASE,
  LOCKED,
  NAME_RULE,
  NEEDS_PASSPHRASE,
  OLD_NEEDED,
  VALUE_TOO_SHORT,
  WRONG_PASSPHRASE,
  type SecretAddInput,
} from "./secrets";
import { applyEvents, EMPTY } from "./transcript";
import type { OctetEvent, Request, SecretList, ThreadSnapshot } from "./types";

type Store = typeof import("./store");
type Switches = {
  without: (name: string | null) => void;
  rights: (to: "everything" | "look") => void;
  secretAsks: (id?: string) => string;
  secretsOnFiles: (on?: boolean) => string;
  server: (to: "on" | "off" | "unreachable") => string;
};
type Backend = Awaited<ReturnType<typeof import("./bridge")["backend"]>>;

/** The pretend Server's and this PC's ids in the pretend Connect (`MOCK_SERVER`, `MOCK_THIS_PC`). */
const SERVER = "d_server4h8x1z";
const PC = "d_thispc7k2m9q";
/** The pretend engine's passphrase, and made-up ones of the tests. */
const PASSPHRASE = "not-a-real-passphrase";
const WRONG = "not-a-real-passphrase-either";
const NEW_PASSPHRASE = "not-a-real-new-passphrase";
/** The pretend engine's values (never sent to the page), and made-up ones of the tests. */
const KEPT_VALUES = ["not-a-real-secret-api-token-0001", "not-a-real-secret-db-password-0002", "not-a-real-secret-deploy-key-0003"];
const VALUE = "not-a-real-secret-value-0004";
const OTHER_VALUE = "not-a-real-secret-value-0005";
const KEY_VALUE = "-----BEGIN NOT A REAL KEY-----\nnot-a-real-secret-key-0006\n-----END NOT A REAL KEY-----";

const tick = (ms = 0) => new Promise<void>((resolve) => setTimeout(resolve, ms));

async function until(what: () => boolean, why: string): Promise<void> {
  for (let waited = 0; waited < 8000; waited += 10) {
    if (what()) return;
    await tick(10);
  }
  throw new Error(`Waited in vain: ${why}`);
}

const pretend = () => (globalThis as unknown as { octetMock: Switches }).octetMock;

/** Every request the page sent an engine, and with the computer it went to (`null`: this one). */
let asked: Request[];
let askedAt: { req: Request; machine: string | null }[];
let questions: Asked[];
let answers: boolean[];
/** What the window's own program was handed, by command. */
let handed: { command: string; input: unknown }[];
/** Everything said on the console. */
let said: string[];
let api: Backend;

async function open(without: string | null = null): Promise<Store> {
  vi.resetModules();
  await import("./mock");
  const bridge = await import("./bridge");
  api = await bridge.backend();
  if (without !== null) pretend().without(without);
  const request = api.request.bind(api);
  api.request = async (req, machine) => {
    asked.push(req);
    askedAt.push({ req, machine: machine ?? null });
    return request(req, machine);
  };
  const secretAdd = api.secretAdd.bind(api);
  api.secretAdd = (input) => {
    handed.push({ command: "secret_add", input: { ...input } });
    return secretAdd(input);
  };
  const secretSet = api.secretSet.bind(api);
  api.secretSet = (name, value) => {
    handed.push({ command: "secret_set", input: { name, value } });
    return secretSet(name, value);
  };
  const secretUnlock = api.secretUnlock.bind(api);
  api.secretUnlock = (passphrase) => {
    handed.push({ command: "secret_unlock", input: { passphrase } });
    return secretUnlock(passphrase);
  };
  const secretAskOnce = api.secretAskOnce.bind(api);
  api.secretAskOnce = (name, passphrase) => {
    handed.push({ command: "secret_ask_once", input: { name, passphrase } });
    return secretAskOnce(name, passphrase);
  };
  const secretPassphrase = api.secretPassphrase.bind(api);
  api.secretPassphrase = (old, next) => {
    handed.push({ command: "secret_passphrase", input: { old, new: next } });
    return secretPassphrase(old, next);
  };
  const store = await import("./store");
  const seen = new Set<number>();
  store.subscribeStore(() => {
    const shown = store.getState().asking;
    if (shown === null || seen.has(shown.id) || answers.length === 0) return;
    seen.add(shown.id);
    const yes = answers.shift()!;
    questions.push(shown);
    queueMicrotask(() => store.answerQuestion(shown.id, { yes, checked: false }));
  });
  await store.start();
  await until(() => store.getState().phase === "ready", "the page never was ready");
  await until(() => store.getState().capabilities !== null, "the engine never said what it can do");
  return store;
}

/** The page with the secrets asked for, as the tab does when it opens. */
async function withSecrets(without: string | null = null): Promise<Store> {
  const store = await open(without);
  await store.loadSecrets(null);
  return store;
}

const kinds = (key: string) => asked.filter((req) => typeof req === "object" && key in req);
const list = (store: Store): SecretList => store.secretsOf(store.getState(), null)!;
const named = (store: Store, name: string) => list(store).secrets.find((secret) => secret.name === name);
const toasts = (store: Store) => store.getState().toasts.map((toast) => toast.text);

/** A screen drawn as text, as a person reads it (first paint only). */
async function drawn(element: () => Promise<unknown>): Promise<string> {
  vi.stubGlobal("self", globalThis);
  vi.stubGlobal("HTMLElement", class {});
  const { renderToString } = await import("react-dom/server");
  const html = renderToString((await element()) as Parameters<typeof renderToString>[0]);
  return html.replace(/&#x27;/g, "'").replace(/&quot;/g, '"').replace(/&amp;/g, "&");
}
const text = (html: string) =>
  html.replace(/<!-- -->/g, "").replace(/<[^>]+>/g, " ").replace(/&gt;/g, ">").replace(/&lt;/g, "<").replace(/\s+/g, " ").trim();

async function section(): Promise<string> {
  return drawn(async () => {
    const React = await import("react");
    const { SecretsSettings } = await import("../components/SecretsSettings");
    return React.createElement(SecretsSettings);
  });
}

async function addDialog(store: Store): Promise<string> {
  return drawn(async () => {
    const React = await import("react");
    const { AddSecretDialog } = await import("../components/SecretsSettings");
    return React.createElement(AddSecretDialog, { list: list(store), onClose: () => undefined });
  });
}

async function transcriptOf(thread: ThreadSnapshot, events: readonly OctetEvent[] | null, store: Store, change = true): Promise<string> {
  const transcript = events === null ? store.getState().transcripts[thread.meta.id]! : applyEvents(EMPTY, events);
  return drawn(async () => {
    const React = await import("react");
    const { Transcript } = await import("../components/Transcript");
    return React.createElement(Transcript, { thread, transcript, change });
  });
}

/** No value or passphrase anywhere the page keeps or says things: the requests, the store, the notices, the console. */
function nothingLeaks(store: Store, secrets: readonly string[]): void {
  const places = {
    requests: JSON.stringify(asked),
    store: JSON.stringify(store.getState()),
    notices: JSON.stringify(store.getState().toasts),
    console: said.join("\n"),
  };
  for (const secret of secrets) {
    for (const [place, words] of Object.entries(places)) expect(words.includes(secret), `${place} has a secret`).toBe(false);
  }
}

const ALL_MADE_UP = [PASSPHRASE, WRONG, NEW_PASSPHRASE, ...KEPT_VALUES, VALUE, OTHER_VALUE, "not-a-real-secret-key-0006"];

beforeEach(() => {
  asked = [];
  askedAt = [];
  questions = [];
  answers = [];
  handed = [];
  said = [];
  for (const level of ["log", "info", "warn", "error", "debug"] as const) {
    vi.spyOn(console, level).mockImplementation((...args: unknown[]) => {
      said.push(args.map((arg) => (typeof arg === "string" ? arg : JSON.stringify(arg))).join(" "));
    });
  }
  vi.stubGlobal("location", { search: "" });
  vi.stubGlobal("window", {});
  vi.stubGlobal("document", { hidden: true, getElementById: () => null });
  vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => undefined, removeItem: () => undefined });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("the Secrets tab", () => {
  it("is offered after Tool servers by an engine that keeps secrets, and the search finds it", async () => {
    const store = await open();
    const { tabOffered, rowShown } = await import("../components/SettingsSearch");
    const { SECTIONS } = await import("./settingstexts");
    const { settingsIndex } = await import("./settingssearch");
    expect(tabOffered(store.getState(), "secrets")).toBe(true);
    const ids = SECTIONS.map((entry) => entry.id);
    expect(ids.indexOf("secrets")).toBe(ids.indexOf("tools") + 1);
    expect(SECTIONS.find((entry) => entry.id === "secrets")).toMatchObject({ label: "Secrets", icon: "key-round" });
    const index = settingsIndex({
      offered: (tab) => tabOffered(store.getState(), tab),
      shown: (row) => rowShown(store.getState(), row),
      atComputer: true,
      say: (words) => words,
      things: {},
    });
    expect(index.filter((entry) => entry.tab === "secrets").map((entry) => entry.title)).toEqual(["Secrets", "Add secret", "Passphrase"]);
  });

  it("does not show at all with an engine from before secrets and no other computer keeping them: nothing asked, nothing drawn", async () => {
    const store = await open("secrets");
    // Server, the one other computer that keeps secrets, is off; Laptop and Workshop keep none.
    pretend().server("off");
    await until(() => store.getState().machines[SERVER]?.reach === "off", "Server never went off");
    await store.loadSecrets(null);
    await tick(50);
    const { tabOffered } = await import("../components/SettingsSearch");
    expect(tabOffered(store.getState(), "secrets")).toBe(false);
    expect(store.hasSecrets(store.getState(), null)).toBe(false);
    expect(store.secretsChoicesOf(store.getState())).toEqual([]);
    expect(kinds("secrets")).toEqual([]);
    expect(store.secretsOf(store.getState(), null)).toBeUndefined();
    expect(await section()).toBe("");
  });

  it("with an engine from before secrets, is offered for the other computer that keeps them, and shows that one's", async () => {
    const store = await open("secrets");
    const { tabOffered } = await import("../components/SettingsSearch");
    expect(tabOffered(store.getState(), "secrets")).toBe(true);
    expect(store.secretsChoicesOf(store.getState())).toEqual([{ machine: SERVER, label: "Server" }]);
    expect(store.secretsMachineOf(store.getState())).toBe(SERVER);
    await store.loadSecrets(SERVER);
    const html = await section();
    expect(text(html)).toContain("Secrets The AI can use these by name in a command. It never sees a value. Server Add secrets on Server:");
    expect(text(html)).toContain("registry-token");
    expect(askedAt.filter(({ req }) => typeof req === "object" && "secrets" in req)).toEqual([{ req: { secrets: {} }, machine: SERVER }]);
  });
});

describe("Settings → Secrets at this computer", () => {
  it("lists each secret with its name in mono, its note, how often it asks and when it was set, under the lock's line", async () => {
    const store = await withSecrets();
    expect(kinds("secrets")).toEqual([{ secrets: {} }]);
    const html = await section();
    const page = text(html);
    expect(page).toContain("Secrets Add secret The AI can use these by name in a command. It never sees a value.");
    expect(page).toContain("Locked Unlock");
    expect(page).toMatch(/api-token The staging API's token, sent as a bearer token\. Value set \d+[dhm] ago Asks every time/);
    expect(page).toMatch(/db-password The billing database, user billing\. Value set \d+[dhm] ago Asks once per thread/);
    expect(page).toMatch(/deploy-key .* Asks every time/);
    expect(html).toContain('class="setting-title mono secret-name"');
    expect(html).toContain('aria-label="Secret actions"');
    expect(html).toContain('aria-label="Passphrase actions"');
    // No field for a value or a passphrase until one is asked for.
    expect(html).not.toContain('type="password"');
    nothingLeaks(store, ALL_MADE_UP);
  });

  it("says when there are none", async () => {
    const store = await open();
    pretend().secretsOnFiles();
    await store.loadSecrets(null);
    expect(text(await section())).toContain("No passphrase Set a passphrase… No secrets yet.");
  });

  it("unlocks through the window's program: a wrong passphrase says so, the right one opens it; Lock now closes it", async () => {
    const store = await withSecrets();
    expect(await store.unlockSecrets(WRONG)).toBe(WRONG_PASSPHRASE);
    expect(list(store).lock).toBe("locked");
    expect(await store.unlockSecrets(PASSPHRASE)).toBeNull();
    expect(list(store).lock).toBe("open");
    expect(toasts(store)).toContain("Unlocked the secrets.");
    expect(handed).toEqual([
      { command: "secret_unlock", input: { passphrase: WRONG } },
      { command: "secret_unlock", input: { passphrase: PASSPHRASE } },
    ]);
    expect(text(await section())).toContain("Unlocked Lock now");
    expect(await store.lockSecrets(null)).toBe(true);
    expect(kinds("secret_lock")).toEqual([{ secret_lock: {} }]);
    expect(list(store).lock).toBe("locked");
    expect(kinds("secret_unlock")).toEqual([]);
    nothingLeaks(store, ALL_MADE_UP);
  });

  it("draws Unlock and the passphrase's forms as password fields that remember nothing", async () => {
    await withSecrets();
    const form = (which: "unlock" | "set" | "change" | "remove") =>
      drawn(async () => {
        const React = await import("react");
        const { PassphraseForm } = await import("../components/SecretsSettings");
        return React.createElement(PassphraseForm, { form: which, onClose: () => undefined });
      });
    const unlock = await form("unlock");
    expect(text(unlock)).toContain("The secrets' passphrase Unlock Cancel");
    expect(unlock).toMatch(/<input[^>]*type="password"[^>]*autoComplete="off"/);
    expect(unlock).toMatch(/data-1p-ignore/);
    expect((await form("set")).match(/type="password"/g)).toHaveLength(2);
    const change = await form("change");
    expect(change.match(/type="password"/g)).toHaveLength(3);
    expect(change).toContain('placeholder="The passphrase now"');
    expect(change).toContain('placeholder="At least 8 characters"');
    expect(text(change)).toContain("Change Cancel");
    const remove = await form("remove");
    expect(remove.match(/type="password"/g)).toHaveLength(1);
    expect(remove).toMatch(/button-danger[^>]*>Remove</);
  });

  it("adds a secret once unlocked: everything to the window's program, nothing in a request", async () => {
    const store = await withSecrets();
    const { addInput, EMPTY_SECRET } = await import("./secrets");
    const input = addInput({ ...EMPTY_SECRET, name: "mail-password", value: `${VALUE}\n`, note: "The mail server, user robot.", rule: "thread" });
    // Locked: the engine says so.
    expect(await store.addSecret(input)).toBe(LOCKED);
    expect(await store.unlockSecrets(PASSPHRASE)).toBeNull();
    expect(await store.addSecret(input)).toBeNull();
    expect(handed.filter((entry) => entry.command === "secret_add").at(-1)).toEqual({
      command: "secret_add",
      input: { name: "mail-password", note: "The mail server, user robot.", rule: "thread", value: VALUE } satisfies SecretAddInput,
    });
    expect(kinds("secret_add")).toEqual([]);
    expect(named(store, "mail-password")).toMatchObject({ note: "The mail server, user robot.", rule: "thread" });
    expect(toasts(store)).toContain("Added mail-password.");
    expect(text(await section())).toMatch(/mail-password The mail server, user robot\. Value set just now Asks once per thread/);
    // A key of several lines is kept as pasted, less one line end at its end.
    expect(await store.addSecret(addInput({ ...EMPTY_SECRET, name: "ssh-key", value: `${KEY_VALUE}\n`, lines: true }))).toBeNull();
    expect(handed.at(-1)?.input).toMatchObject({ name: "ssh-key", value: KEY_VALUE });
    nothingLeaks(store, ALL_MADE_UP);
  });

  it("draws Add with its fields, and no step first where the secrets are open", async () => {
    const store = await withSecrets();
    expect(await store.unlockSecrets(PASSPHRASE)).toBeNull();
    const dialog = await addDialog(store);
    const words = text(dialog);
    for (const label of ["Add a secret", "Name", "Value", "Several lines", "Note for the AI", "Ask me", "Every time", "Once per thread", "Cancel", "Add"]) {
      expect(words, label).toContain(label);
    }
    expect(dialog).toMatch(/<input class="text-input mono" type="text"[^>]*placeholder="api-token"/);
    expect(dialog).toMatch(/<input class="text-input mono" type="password"[^>]*placeholder="Never shown again"/);
    expect(dialog).toContain('placeholder="What it is for. The AI sees this, never the value."');
    expect(dialog).toMatch(/role="switch" aria-checked="false" aria-label="Several lines"/);
    // The name's rule is not said while nothing breaks it.
    expect(words).not.toContain(NAME_RULE);
    expect(words).not.toContain(NEEDS_PASSPHRASE);
  });

  it("asks the passphrase of locked secrets first in Add", async () => {
    const store = await withSecrets();
    const words = text(await addDialog(store));
    expect(words).toContain("Add a secret The secrets' passphrase Cancel Unlock");
    expect(words).not.toContain("Note for the AI");
  });

  it("where a passphrase is required and none is set, asks it first, twice, with the reason; then adds", async () => {
    const store = await open();
    pretend().secretsOnFiles();
    await store.loadSecrets(null);
    expect(list(store)).toMatchObject({ lock: "none", lock_required: true, secrets: [] });
    // Without one the engine refuses with its sentence.
    expect(await store.addSecret({ name: "api-token", rule: "ask", value: VALUE })).toBe(NEEDS_PASSPHRASE);
    const first = await addDialog(store);
    expect(text(first)).toContain(`Add a secret ${NEEDS_PASSPHRASE}`);
    expect(first.match(/type="password"/g)).toHaveLength(2);
    expect(first).toContain('aria-label="The same passphrase again"');
    expect(text(first)).toContain("Cancel Set the passphrase");
    expect(text(first)).not.toContain("Note for the AI");
    // The step: set, through the window's program; the lock is open at once.
    expect(await store.secretsPassphrase(null, NEW_PASSPHRASE)).toBeNull();
    expect(handed.at(-1)).toEqual({ command: "secret_passphrase", input: { old: null, new: NEW_PASSPHRASE } });
    expect(list(store).lock).toBe("open");
    expect(text(await addDialog(store))).toContain("Note for the AI");
    expect(await store.addSecret({ name: "api-token", rule: "ask", value: VALUE })).toBeNull();
    expect(named(store, "api-token")).toBeDefined();
    // Where it is required, it cannot be removed.
    expect(await store.secretsPassphrase(NEW_PASSPHRASE, null)).toBe(KEEPS_PASSPHRASE);
    expect(list(store).lock).toBe("open");
    nothingLeaks(store, ALL_MADE_UP);
  });

  it("says the engine's refusals as they come", async () => {
    const store = await withSecrets();
    expect(await store.unlockSecrets(PASSPHRASE)).toBeNull();
    expect(await store.addSecret({ name: "Bad Name", value: VALUE })).toBe(NAME_RULE);
    expect(await store.addSecret({ name: "short-one", value: "made-up" })).toBe(VALUE_TOO_SHORT);
    expect(await store.addSecret({ name: "api-token", value: VALUE })).toBe("There is already a secret called api-token.");
    expect(await store.addSecret({ name: "two-lines", note: "one\ntwo", value: VALUE })).toBe("A secret's note is one line.");
    expect(await store.changeSecret(null, "api-token", { note: "one\ntwo" })).toBe("A secret's note is one line.");
    expect(await store.secretsPassphrase(null, NEW_PASSPHRASE)).toBe(OLD_NEEDED);
    expect(await store.secretsPassphrase(PASSPHRASE, "short")).toBe("A passphrase needs at least 8 characters.");
    expect(list(store).secrets.map((secret) => secret.name)).toEqual(["api-token", "db-password", "deploy-key"]);
    nothingLeaks(store, ALL_MADE_UP);
  });

  it("replaces a value through the window's program; the time it was set moves", async () => {
    const store = await withSecrets();
    expect(await store.unlockSecrets(PASSPHRASE)).toBeNull();
    const before = named(store, "db-password")!.changed;
    expect(await store.replaceSecret("db-password", OTHER_VALUE)).toBeNull();
    expect(handed.at(-1)).toEqual({ command: "secret_set", input: { name: "db-password", value: OTHER_VALUE } });
    expect(kinds("secret_set")).toEqual([]);
    expect(named(store, "db-password")!.changed).not.toBe(before);
    expect(toasts(store)).toContain("Replaced the value of db-password.");
    const dialog = await drawn(async () => {
      const React = await import("react");
      const { ReplaceValueDialog } = await import("../components/SecretsSettings");
      return React.createElement(ReplaceValueDialog, { name: "db-password", list: list(store), onClose: () => undefined });
    });
    expect(text(dialog)).toContain("Replace the value of db-password Value Several lines Cancel Replace");
    expect(dialog).toMatch(/type="password"/);
    nothingLeaks(store, ALL_MADE_UP);
  });

  it("changes only what Change… changed, and removes a secret after Octet's question", async () => {
    const store = await withSecrets();
    const { secretChangeOf } = await import("./secrets");
    // Asking more often goes as it always did.
    const secret = named(store, "db-password")!;
    expect(await store.changeSecret(null, "db-password", secretChangeOf(secret, { note: secret.note, rule: "ask" }))).toBeNull();
    expect(kinds("secret_change")).toEqual([{ secret_change: { name: "db-password", rule: "ask" } }]);
    expect(named(store, "db-password")).toMatchObject({ rule: "ask", changed: secret.changed });
    // Nothing changed: nothing sent.
    expect(await store.changeSecret(null, "db-password", {})).toBeNull();
    expect(kinds("secret_change")).toHaveLength(1);
    const changing = await drawn(async () => {
      const React = await import("react");
      const { ChangeSecretForm } = await import("../components/SecretsSettings");
      return React.createElement(ChangeSecretForm, { secret: { ...named(store, "db-password")!, rule: "thread" }, onClose: () => undefined });
    });
    expect(text(changing)).toContain("Note for the AI Ask me Every time Once per thread Save Cancel");
    expect(changing).toMatch(/role="radio" aria-checked="true"[^>]*>Once per thread/);
    answers = [false];
    expect(await store.askRemoveSecret(null, "api-token")).toBe(false);
    expect(kinds("secret_remove")).toEqual([]);
    answers = [true];
    expect(await store.askRemoveSecret(null, "api-token")).toBe(true);
    expect(questions.at(-1)).toMatchObject({
      title: "Remove the secret api-token?",
      body: "Its value is deleted from this computer.",
      yes: "Remove",
      destroys: true,
    });
    expect(kinds("secret_remove")).toEqual([{ secret_remove: { name: "api-token" } }]);
    expect(named(store, "api-token")).toBeUndefined();
  });

  it("changes the passphrase, removes it after Octet's question, and sets one again", async () => {
    const store = await withSecrets();
    expect(await store.secretsPassphrase(PASSPHRASE, NEW_PASSPHRASE)).toBeNull();
    expect(toasts(store)).toContain("Changed the secrets' passphrase.");
    expect(list(store).lock).toBe("open");
    expect(await store.lockSecrets(null)).toBe(true);
    expect(await store.unlockSecrets(PASSPHRASE)).toBe(WRONG_PASSPHRASE);
    expect(await store.unlockSecrets(NEW_PASSPHRASE)).toBeNull();
    // Removing is asked first (the form asks, then sends the passphrase it has now).
    answers = [false];
    expect(await store.askRemovePassphrase()).toBe(false);
    answers = [true];
    expect(await store.askRemovePassphrase()).toBe(true);
    expect(questions.at(-1)).toMatchObject({ title: "Remove the secrets' passphrase?", yes: "Remove", destroys: true });
    expect(await store.secretsPassphrase(NEW_PASSPHRASE, null)).toBeNull();
    expect(list(store).lock).toBe("none");
    expect(toasts(store)).toContain("The secrets have no passphrase now.");
    const page = text(await section());
    expect(page).toContain("No passphrase Set a passphrase…");
    // Without a lock (where the key store allows it) a value is added with no step first.
    expect(text(await addDialog(store))).toContain("Note for the AI");
    expect(await store.addSecret({ name: "no-lock-one", value: VALUE })).toBeNull();
    expect(await store.secretsPassphrase(null, PASSPHRASE)).toBeNull();
    expect(list(store).lock).toBe("open");
    expect(handed.filter((entry) => entry.command === "secret_passphrase").map((entry) => entry.input)).toEqual([
      { old: PASSPHRASE, new: NEW_PASSPHRASE },
      { old: NEW_PASSPHRASE, new: null },
      { old: null, new: PASSPHRASE },
    ]);
    expect(kinds("secret_passphrase")).toEqual([]);
    nothingLeaks(store, ALL_MADE_UP);
  });
});

describe("a device that may only look", () => {
  it("sees the rows and the lock's state, and no controls", async () => {
    const store = await withSecrets();
    pretend().rights("look");
    await until(() => store.getState().connect?.rights === "look", "the rights never came");
    const html = await section();
    const words = text(html);
    expect(words).toContain("api-token");
    expect(words).toContain("Locked");
    expect(words).toContain("Asks every time");
    expect(words).not.toContain("Add secret");
    expect(words).not.toContain("Unlock");
    expect(words).not.toContain("octet secret");
    expect(html).not.toContain("Secret actions");
    expect(html).not.toContain("Passphrase actions");
  });
});

describe("on another device", () => {
  it("on the phone, the same row of computers, starting at the one standing in; the PC's secrets chosen: commands for what needs a value, the rest works", async () => {
    const page = await openPhone("?phone");
    const store = page.store as Store;
    const { tabOffered } = await import("../components/SettingsSearch");
    // Server stands in first: it is where the row starts, by its name.
    expect(tabOffered(store.getState(), "secrets")).toBe(true);
    expect(store.secretsChoicesOf(store.getState())).toEqual([
      { machine: null, label: "Server" },
      { machine: PC, label: "PC" },
    ]);
    expect(store.secretsMachineOf(store.getState())).toBeNull();
    expect(store.secretsHere(null)).toBe(false);
    await store.loadSecrets(null);
    expect(list(store)).toMatchObject({ lock: "locked", lock_required: true });
    expect(list(store).secrets.map((secret) => secret.name)).toEqual(["registry-token", "smtp-password"]);
    const server = text(await section());
    expect(server).toContain("Server PC Add secrets on Server: octet secret add <name>");
    // The PC chosen.
    store.chooseSecretsMachine(PC);
    await until(() => store.secretsOf(store.getState(), PC) !== undefined, "the PC's secrets never came");
    expect(store.secretsMachineOf(store.getState())).toBe(PC);
    expect(page.asked.filter(({ req }) => typeof req === "object" && "secrets" in req).at(-1)).toEqual({ req: { secrets: {} }, machine: PC });
    expect(store.secretsOf(store.getState(), PC)!.secrets.map((secret) => secret.name)).toEqual(["api-token", "db-password", "deploy-key"]);
    const html = await section();
    const words = text(html);
    expect(words).toContain("Add secrets on PC: octet secret add <name>");
    expect(words).not.toContain("registry-token");
    expect(words).toContain("Locked Unlock");
    expect(html).toMatch(/<button type="button" class="segment segment-selected" aria-pressed="true"[^>]*>PC<\/button>/);
    // No field for a value or a passphrase anywhere on this device.
    expect(html).not.toContain('type="password"');
    expect(html).not.toContain("<textarea");
    // What needs no value works from here: Change…, Lock now, Remove (on the PC).
    const seen = new Set<number>();
    const posed: Asked[] = [];
    store.subscribeStore(() => {
      const shown = store.getState().asking;
      if (shown === null || seen.has(shown.id)) return;
      seen.add(shown.id);
      posed.push(shown);
      queueMicrotask(() => store.answerQuestion(shown.id, { yes: true, checked: false }));
    });
    expect(await store.changeSecret(PC, "db-password", { note: "The billing database." })).toBeNull();
    expect(await store.lockSecrets(PC)).toBe(true);
    expect(await store.askRemoveSecret(PC, "deploy-key")).toBe(true);
    expect(posed.at(-1)?.body).toBe("Its value is deleted from PC.");
    expect(page.asked.filter(({ req }) => typeof req === "object" && ("secret_change" in req || "secret_lock" in req || "secret_remove" in req))).toEqual([
      { req: { secret_change: { name: "db-password", note: "The billing database." } }, machine: PC },
      { req: { secret_lock: {} }, machine: PC },
      { req: { secret_remove: { name: "deploy-key" } }, machine: PC },
    ]);
    expect(store.secretsOf(store.getState(), PC)!.secrets.map((secret) => secret.name)).toEqual(["api-token", "db-password"]);
    // The phone's program has no secret commands at all: the page never asks it for one.
    expect([...page.used].filter((name) => /secret/i.test(name))).toEqual([]);
  });
});

describe("another computer's secrets, chosen at this computer", () => {
  /** This computer's tab with Server chosen in the row of computers. */
  async function onServer(): Promise<Store> {
    const store = await open();
    store.chooseSecretsMachine(SERVER);
    await until(() => store.secretsOf(store.getState(), SERVER) !== undefined, "Server's secrets never came");
    return store;
  }
  const drawnRow = (store: Store, open: "replace" | "change" | null) =>
    drawn(async () => {
      const React = await import("react");
      const { SecretRow } = await import("../components/SecretsSettings");
      const secret = store.secretsOf(store.getState(), SERVER)!.secrets[0]!;
      return React.createElement(SecretRow, {
        machine: SERVER,
        lock: "locked",
        secret,
        change: true,
        here: false,
        computer: "Server",
        open,
        setOpen: () => undefined,
        replace: () => undefined,
      });
    });
  const drawnLock = (store: Store, open: "set" | "unlock" | "change" | "remove" | null) =>
    drawn(async () => {
      const React = await import("react");
      const { LockLine } = await import("../components/SecretsSettings");
      return React.createElement(LockLine, {
        machine: SERVER,
        list: store.secretsOf(store.getState(), SERVER)!,
        change: true,
        here: false,
        computer: "Server",
        open,
        setOpen: () => undefined,
      });
    });

  it("offers the row of computers: This PC and Server (Laptop and Workshop keep none)", async () => {
    const store = await open();
    expect(store.secretsChoicesOf(store.getState())).toEqual([
      { machine: null, label: "This PC" },
      { machine: SERVER, label: "Server" },
    ]);
    expect(store.secretsMachineOf(store.getState())).toBeNull();
    await store.loadSecrets(null);
    const html = await section();
    expect(html).toMatch(/<div class="segments secrets-machines" role="group" aria-label="Whose secrets">/);
    expect(text(html)).toContain("It never sees a value. This PC Server Locked Unlock");
    expect(html).toMatch(/class="segment segment-selected" aria-pressed="true" title="The secrets on this computer">This PC</);
    // Nothing asked of Server until it is chosen.
    expect(askedAt.filter(({ machine }) => machine === SERVER).filter(({ req }) => typeof req === "object" && "secrets" in req)).toEqual([]);
  });

  it("has no row when Server is off (the others keep none)", async () => {
    const store = await open();
    pretend().server("off");
    await until(() => store.getState().machines[SERVER]?.reach === "off", "Server never went off");
    expect(store.secretsChoicesOf(store.getState())).toEqual([]);
    await store.loadSecrets(null);
    const html = await section();
    expect(html).not.toContain("secrets-machines");
    expect(text(html)).toContain("api-token");
  });

  it("chosen, shows Server's rows and its lock from its own engine, with the commands to type there and no field for a value", async () => {
    const store = await onServer();
    expect(store.secretsMachineOf(store.getState())).toBe(SERVER);
    expect(askedAt.filter(({ req }) => typeof req === "object" && "secrets" in req).at(-1)).toEqual({ req: { secrets: {} }, machine: SERVER });
    expect(store.secretsOf(store.getState(), SERVER)).toMatchObject({ lock: "locked", lock_required: true });
    expect(store.secretsHere(SERVER)).toBe(false);
    const html = await section();
    const words = text(html);
    expect(words).toContain("Secrets The AI can use these by name in a command. It never sees a value. This PC Server");
    expect(words).toContain("Add secrets on Server: octet secret add <name>");
    expect(words).toMatch(/registry-token Pushes the billing API's images to the registry\. Value set \d+[dhm] ago Asks every time/);
    expect(words).toMatch(/smtp-password The mail relay, user robot\. Value set \d+[dhm] ago Asks once per thread/);
    expect(words).toContain("Locked Unlock");
    expect(words).not.toContain("api-token");
    expect(html).toMatch(/class="segment segment-selected" aria-pressed="true"[^>]*>Server</);
    expect(html).not.toContain('type="password"');
    expect(html).not.toContain("<textarea");
    // Unlock, the passphrase's changes and Replace the value… show the command to type on Server, never a field.
    for (const [form, said] of [
      ["unlock", "Unlock them on Server: octet secret unlock"],
      ["set", "Set the passphrase on Server: octet secret passphrase"],
      ["change", "Change the passphrase on Server: octet secret passphrase"],
      ["remove", "Remove the passphrase on Server: octet secret passphrase --remove"],
    ] as const) {
      const lock = await drawnLock(store, form);
      expect(text(lock), form).toContain(said);
      expect(lock, form).not.toContain('type="password"');
    }
    const replacing = await drawnRow(store, "replace");
    expect(text(replacing)).toContain("Replace its value on Server: octet secret set registry-token");
    expect(replacing).not.toContain('type="password"');
    expect(replacing).not.toContain("<textarea");
    // (Change… has no value in it: it is drawn there as here.)
    expect(text(await drawnRow(store, "change"))).toContain("Note for the AI Ask me Every time Once per thread Save Cancel");
    // The window's own program is never handed anything for another computer.
    expect(handed).toEqual([]);
  });

  it("sends Change…, Remove (asked, naming Server) and Lock now to Server, and keeps the list from its notices", async () => {
    const store = await onServer();
    expect(await store.changeSecret(SERVER, "smtp-password", { rule: "ask" })).toBeNull();
    expect(await store.lockSecrets(SERVER)).toBe(true);
    answers = [true];
    expect(await store.askRemoveSecret(SERVER, "registry-token")).toBe(true);
    expect(questions.at(-1)).toMatchObject({ title: "Remove the secret registry-token?", body: "Its value is deleted from Server." });
    expect(askedAt.filter(({ req }) => typeof req === "object" && Object.keys(req)[0]!.startsWith("secret_"))).toEqual([
      { req: { secret_change: { name: "smtp-password", rule: "ask" } }, machine: SERVER },
      { req: { secret_lock: {} }, machine: SERVER },
      { req: { secret_remove: { name: "registry-token" } }, machine: SERVER },
    ]);
    expect(store.secretsOf(store.getState(), SERVER)!.secrets).toEqual([expect.objectContaining({ name: "smtp-password", rule: "ask" })]);
    // A change made on Server by something else: its notice keeps the list current.
    const before = askedAt.length;
    await api.request({ secret_change: { name: "smtp-password", note: "The mail relay." } }, SERVER);
    await until(() => store.secretsOf(store.getState(), SERVER)!.secrets[0]?.note === "The mail relay.", "the notice never came");
    expect(askedAt.slice(before + 1).filter(({ req }) => typeof req === "object" && "secrets" in req)).toEqual([]);
    // This computer's list is not touched by any of it.
    expect(store.secretsOf(store.getState(), null)).toBeUndefined();
    expect(handed).toEqual([]);
    nothingLeaks(store, ALL_MADE_UP);
  });

  it("falls back to this computer when Server goes away, with nothing of Server's left", async () => {
    const store = await onServer();
    await store.loadSecrets(null);
    pretend().server("off");
    await until(() => store.getState().machines[SERVER]?.reach === "off", "Server never went off");
    expect(store.getState().secretsMachine).toBeNull();
    expect(store.secretsMachineOf(store.getState())).toBeNull();
    expect(store.getState().secrets[SERVER]).toBeUndefined();
    const html = await section();
    expect(html).not.toContain("secrets-machines");
    expect(text(html)).not.toContain("registry-token");
    expect(text(html)).toContain("api-token");
    // Back on: the row is there again, this computer still chosen.
    pretend().server("on");
    await until(() => store.secretsChoicesOf(store.getState()).length === 2, "Server never came back");
    expect(store.secretsMachineOf(store.getState())).toBeNull();
  });

  it("on a device that may only look at Server: its rows, and no controls", async () => {
    const store = await onServer();
    pretend().rights("look");
    await until(() => store.getState().connect?.rights === "look", "the rights never came");
    const html = await section();
    const words = text(html);
    expect(words).toContain("registry-token");
    expect(words).toContain("Locked");
    expect(words).not.toContain("Unlock");
    expect(words).not.toContain("octet secret");
    expect(html).not.toContain("Secret actions");
    expect(html).not.toContain("Passphrase actions");
    expect(html).not.toContain('type="password"');
  });
});

describe("asking only once per thread (needs the passphrase)", () => {
  const step = (road: "change" | "passphrase" | "elsewhere", problem: string | null = null) =>
    drawn(async () => {
      const React = await import("react");
      const { AskOnceStep } = await import("../components/SecretsSettings");
      return React.createElement(AskOnceStep, {
        road,
        name: "api-token",
        computer: "Server",
        passphrase: "",
        busy: false,
        problem,
        onPassphrase: () => undefined,
      });
    });
  const secretChanges = () => askedAt.filter(({ req }) => typeof req === "object" && "secret_change" in req);

  it("draws the passphrase field only at this computer, the command elsewhere, and nothing on the old road", async () => {
    await open();
    const here = await step("passphrase");
    expect(text(here)).toBe("The secrets' passphrase Asking only once per thread needs the passphrase.");
    expect(here).toMatch(/<input[^>]*type="password"[^>]*autoComplete="off"/);
    expect(here).toMatch(/data-1p-ignore/);
    expect(text(await step("passphrase", WRONG_PASSPHRASE))).toContain(
      `Asking only once per thread needs the passphrase. ${WRONG_PASSPHRASE}`,
    );
    const elsewhere = await step("elsewhere");
    expect(text(elsewhere)).toBe("Let it ask once per thread on Server: octet secret change api-token --ask thread");
    expect(elsewhere).not.toContain('type="password"');
    expect(await step("change")).toBe("");
    // Change… opens on how the secret asks now: no field until Once per thread is chosen.
    const store = await withSecrets();
    const form = await drawn(async () => {
      const React = await import("react");
      const { ChangeSecretForm } = await import("../components/SecretsSettings");
      return React.createElement(ChangeSecretForm, { secret: named(store, "api-token")!, lock: "locked", onClose: () => undefined });
    });
    expect(form).not.toContain('type="password"');
    expect(form).toMatch(/role="radio" aria-checked="true"[^>]*>Every time/);
  });

  it("at this computer: the engine refuses it in a request; Save hands name and passphrase to the program, the note alone to the request; wrong, then right", async () => {
    const store = await withSecrets();
    const secret = named(store, "api-token")!;
    // The old road is refused by the engine now, with the contract's sentence.
    expect(await store.changeSecret(null, "api-token", { rule: "thread" })).toBe(
      "Asking only once per thread needs the secrets' passphrase, typed at the computer itself.",
    );
    asked = [];
    askedAt = [];
    // Nothing typed: said at once, nothing handed on.
    expect(await store.saveSecretChange(null, secret, { note: secret.note, rule: "thread", passphrase: "" }, "locked")).toBe("Type the passphrase.");
    expect(handed).toEqual([]);
    // Wrong: the engine's sentence; nothing changed, no request.
    const form = { note: "The staging API's token.", rule: "thread" as const };
    expect(await store.saveSecretChange(null, secret, { ...form, passphrase: WRONG }, "locked")).toBe(WRONG_PASSPHRASE);
    expect(secretChanges()).toEqual([]);
    expect(named(store, "api-token")).toMatchObject({ rule: "ask", note: secret.note });
    // Right: the program had the name and the passphrase, the request only the note.
    expect(await store.saveSecretChange(null, secret, { ...form, passphrase: PASSPHRASE }, "locked")).toBeNull();
    expect(handed).toEqual([
      { command: "secret_ask_once", input: { name: "api-token", passphrase: WRONG } },
      { command: "secret_ask_once", input: { name: "api-token", passphrase: PASSPHRASE } },
    ]);
    expect(secretChanges()).toEqual([{ req: { secret_change: { name: "api-token", note: "The staging API's token." } }, machine: null }]);
    expect(kinds("secret_ask_once")).toEqual([]);
    expect(named(store, "api-token")).toMatchObject({ rule: "thread", note: "The staging API's token." });
    // The lock stays as it was.
    expect(list(store).lock).toBe("locked");
    expect(toasts(store)).toContain("api-token asks once per thread now.");
    nothingLeaks(store, ALL_MADE_UP);
  });

  it("says the five-wrong wait under the field as the engine does", async () => {
    const store = await withSecrets();
    const secret = named(store, "deploy-key")!;
    const form = { note: secret.note, rule: "thread" as const, passphrase: WRONG };
    for (let tries = 0; tries < 5; tries += 1) {
      expect(await store.saveSecretChange(null, secret, form, "locked")).toBe(WRONG_PASSPHRASE);
    }
    expect(await store.saveSecretChange(null, secret, { ...form, passphrase: PASSPHRASE }, "locked")).toBe(
      "Five wrong passphrases in a row: try again in a minute.",
    );
    const { fieldOf } = await import("./secrets");
    expect(fieldOf("Five wrong passphrases in a row: try again in a minute.")).toBe("passphrase");
    expect(named(store, "deploy-key")!.rule).toBe("ask");
    nothingLeaks(store, ALL_MADE_UP);
  }, 15_000);

  it("where the secrets have no passphrase, and back to every time: secret_change with the rule, as before", async () => {
    const store = await withSecrets();
    expect(await store.secretsPassphrase(PASSPHRASE, null)).toBeNull();
    expect(list(store).lock).toBe("none");
    const secret = named(store, "api-token")!;
    expect(await store.saveSecretChange(null, secret, { note: secret.note, rule: "thread", passphrase: "" }, "none")).toBeNull();
    const thread = named(store, "db-password")!;
    expect(await store.saveSecretChange(null, thread, { note: thread.note, rule: "ask", passphrase: "" }, "none")).toBeNull();
    expect(kinds("secret_change")).toEqual([
      { secret_change: { name: "api-token", rule: "thread" } },
      { secret_change: { name: "db-password", rule: "ask" } },
    ]);
    expect(handed.filter((entry) => entry.command === "secret_ask_once")).toEqual([]);
  });

  it("at another computer (chosen in the row): the command to type there, and only the note sent", async () => {
    const store = await open();
    store.chooseSecretsMachine(SERVER);
    await until(() => store.secretsOf(store.getState(), SERVER) !== undefined, "Server's secrets never came");
    const secret = store.secretsOf(store.getState(), SERVER)!.secrets.find((entry) => entry.name === "registry-token")!;
    expect(secret.rule).toBe("ask");
    expect(await store.saveSecretChange(SERVER, secret, { note: "Pushes the images.", rule: "thread", passphrase: "" }, "locked")).toBeNull();
    expect(secretChanges()).toEqual([{ req: { secret_change: { name: "registry-token", note: "Pushes the images." } }, machine: SERVER }]);
    expect(store.secretsOf(store.getState(), SERVER)!.secrets[0]).toMatchObject({ name: "registry-token", rule: "ask", note: "Pushes the images." });
    // Nothing changed but the rule: nothing is sent at all.
    expect(await store.saveSecretChange(SERVER, { ...secret, note: "Pushes the images." }, { note: "Pushes the images.", rule: "thread", passphrase: "" }, "locked")).toBeNull();
    expect(secretChanges()).toHaveLength(1);
    expect(handed).toEqual([]);
    // Drawn in that computer's row: the command, no password field.
    const changing = await drawn(async () => {
      const React = await import("react");
      const { AskOnceStep } = await import("../components/SecretsSettings");
      const { askRoad } = await import("./secrets");
      return React.createElement(AskOnceStep, {
        road: askRoad(secret, "thread", "locked", store.secretsHere(SERVER)),
        name: secret.name,
        computer: store.secretsComputer(store.getState(), SERVER),
        passphrase: "",
        busy: false,
        problem: null,
        onPassphrase: () => undefined,
      });
    });
    expect(text(changing)).toBe("Let it ask once per thread on Server: octet secret change registry-token --ask thread");
    expect(changing).not.toContain('type="password"');
  });

  it("on a phone: the command to type at the computer standing in, and only the note sent", async () => {
    const page = await openPhone("?phone");
    const store = page.store as Store;
    await store.loadSecrets(null);
    const secret = store.secretsOf(store.getState(), null)!.secrets.find((entry) => entry.name === "registry-token")!;
    expect(await store.saveSecretChange(null, secret, { note: "Pushes the images.", rule: "thread", passphrase: "" }, "locked")).toBeNull();
    expect(page.asked.filter(({ req }) => typeof req === "object" && "secret_change" in req)).toEqual([
      { req: { secret_change: { name: "registry-token", note: "Pushes the images." } }, machine: null },
    ]);
    expect([...page.used].filter((name) => /secret/i.test(name))).toEqual([]);
  });
});

describe("the question a use raises", () => {
  const ID = "octet-secret-mock1";
  const COMMAND = 'curl -s -H "Authorization: Bearer $secret(api-token)" https://staging.example.com/api/health';
  async function asking(store: Store): Promise<void> {
    store.selectThread("t15");
    await until(() => store.getState().transcripts.t15 !== undefined, "the thread never opened");
    pretend().secretAsks("t15");
    await until(() => store.getState().transcripts.t15?.pending.includes(ID) === true, "the question never came");
  }
  const thread = (store: Store) => store.getState().threads.t15!;
  const secretItems = (store: Store) =>
    store.getState().transcripts.t15!.items.filter((item) => item.type === "tool" && item.secret !== undefined);

  it("is the thread's card: Run a command with the secret api-token, the command whole; allowed, the command runs", async () => {
    const store = await open();
    await asking(store);
    await until(() => thread(store).meta.status === "waiting_approval", "the thread never waited");
    const card = await transcriptOf(thread(store), null, store);
    const words = text(card);
    expect(words).toContain(`Run a command with the secret api-token ${COMMAND} Allow Deny`);
    expect(words).not.toContain("Allow for this thread");
    expect(card).toMatch(/<pre class="approval-script" tabindex="0" aria-label="The command, in full">/);
    store.approve("t15", ID, "allow");
    await until(() => kinds("approve").length > 0, "never answered");
    expect(kinds("approve")).toEqual([{ approve: { thread: "t15", approval_id: ID, decision: "allow" } }]);
    await until(() => secretItems(store).some((item) => item.type === "tool" && item.result !== null), "the use never ended");
    const ran = secretItems(store)[0]!;
    expect(ran.type === "tool" && ran.result?.output).toContain("[secret api-token]");
    expect(text(await transcriptOf(thread(store), null, store))).toContain(`Ran with api-token ${COMMAND}`);
  });

  it("denied: the AI is told no, and the line says why", async () => {
    const store = await open();
    await asking(store);
    store.approve("t15", ID, "deny");
    await until(
      () => secretItems(store).some((item) => item.type === "tool" && item.result?.isError === true),
      "the refusal never came",
    );
    const words = text(await transcriptOf(thread(store), null, store));
    expect(words).toContain(`Not run with api-token ${COMMAND}`);
    expect(words).toContain("The person said no.");
    expect(words).toContain("Denied Run a command with the secret api-token");
  });

  it("cannot be answered on a device that may only look", async () => {
    const store = await open();
    await asking(store);
    const card = await transcriptOf(thread(store), null, store, false);
    expect(text(card)).toContain("It has to be answered on a device that may do more than look.");
    expect(card).toMatch(/<div class="approval-actions" hidden="">/);
  });
});

describe("a use in the thread", () => {
  it("shows the pretend thread's look at the secrets and its command that ran with api-token, cleaned", async () => {
    const store = await open();
    store.selectThread("t11");
    await until(() => (store.getState().transcripts.t11?.items.length ?? 0) > 0, "the thread never opened");
    const { secretUseHead } = await import("./secrets");
    const uses = store.getState().transcripts.t11!.items.flatMap((item) =>
      item.type === "tool" && item.secret !== undefined ? [{ head: secretUseHead(item.secret, item.result?.isError === true), item }] : [],
    );
    expect(uses.map((use) => use.head)).toEqual(["Looked at the secrets", "Ran with api-token"]);
    expect(uses[1]!.item.type === "tool" && uses[1]!.item.summary).toBe(
      'curl -s -H "Authorization: Bearer $secret(api-token)" https://staging.example.com/api/health',
    );
    expect(uses[1]!.item.type === "tool" && uses[1]!.item.result?.output).toContain("[secret api-token]");
    // (The finished turn folds its work under its action-oriented work summary, as every finished turn does.)
    expect(text(await transcriptOf(store.getState().threads.t11!, null, store))).toContain("Ran a command, ran a tool The staging API answers");
    nothingLeaks(store, ALL_MADE_UP);
  });

  it("draws the look as Looked at the secrets, a command with two secrets by their names, and one with more by how many", async () => {
    const store = await open();
    const running: ThreadSnapshot = { ...store.getState().threads.t15!, meta: { ...store.getState().threads.t15!.meta, status: "running" } };
    const ok = JSON.stringify({ exit_code: 0, stdout: "[secret db-password]", stderr: "", cut: false, timed_out: false });
    const happened = [
      { type: "user_message", text: "Back up the database" },
      { type: "turn_started", target: { provider: "claude", model: "opus" } },
      { type: "tool_call", id: "c0", name: "mcp__octet__secret_list", input: {} },
      { type: "tool_result", id: "c0", output: '{"secrets":[],"locked":false}' },
      {
        type: "tool_call",
        id: "c1",
        name: "mcp__octet__secret_run",
        input: { command: 'pg_dump "postgres://billing:$secret(db-password)@db/billing" | curl -H "Authorization: Bearer $secret(api-token)" -T - https://backup.example.com' },
      },
      { type: "tool_result", id: "c1", output: ok },
      { type: "tool_call", id: "c2", name: "secret_run", input: { command: "echo $secret(a) $secret(b) $secret(c)" } },
      { type: "tool_result", id: "c2", output: ok },
    ];
    const events = happened.map((kind, at) => ({ seq: at + 1, ts: `2026-12-04T10:00:0${at}Z`, kind })) as OctetEvent[];
    const words = text(await transcriptOf(running, events, store));
    expect(words).toContain("Looked at the secrets");
    expect(words).toContain("Ran with db-password and api-token pg_dump");
    expect(words).toContain("Ran with 3 secrets echo $secret(a) $secret(b) $secret(c)");
  });
});
