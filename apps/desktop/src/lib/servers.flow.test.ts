// A project's servers (capability `project_servers`), as the page does it
// against the stand-in engine and the stand-in window program: the section's
// rows and states; Add with a made key (its public key shown at once), with
// the person's own key file (a locked one asks its passphrase, an RSA one is
// refused), where a key must be locked (refused with the engine's sentence,
// then required); Unlock right and wrong; Lock now; Forget its identity;
// Change…; Remove; the question a use raises, allowed and denied, and its line
// in the transcript; and that no passphrase or key is in any request the
// engine was sent, in the store, in a notice or on the console. Also: an
// engine without servers, a device that may only look, and a project whose
// servers are kept on another computer (the phone).

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Asked } from "./confirm";
import { openPhone } from "./phone.fixture";
import { EMPTY_ADD, KEY_FILE_LOCKED, NEEDS_PASSPHRASE, WRONG_PASSPHRASE, type AddForm, type ServerAddInput } from "./servers";
import { applyEvents, EMPTY } from "./transcript";
import type { OctetEvent, Request, ThreadSnapshot } from "./types";

type Store = typeof import("./store");
type Switches = {
  without: (name: string | null) => void;
  rights: (to: "everything" | "look") => void;
  serverAsks: (id?: string, first?: boolean) => string;
  serverKeysLocked: (on?: boolean) => string;
  keyFile: (path: string | null) => string;
};
type Backend = Awaited<ReturnType<typeof import("./bridge")["backend"]>>;

const API = "C:\\Users\\sam\\Projects\\billing-api";
const PASSPHRASE = "correct horse battery";
const MY_PASSPHRASE = "a long passphrase of mine";
const FILE_PASSPHRASE = "the key file's own words";
const NO_RSA = "Octet does not use RSA keys. Let Octet make a new key, or use an Ed25519 key.";

const tick = (ms = 0) => new Promise<void>((resolve) => setTimeout(resolve, ms));

async function until(what: () => boolean, why: string): Promise<void> {
  for (let waited = 0; waited < 8000; waited += 10) {
    if (what()) return;
    await tick(10);
  }
  throw new Error(`Waited in vain: ${why}`);
}

const pretend = () => (globalThis as unknown as { octetMock: Switches }).octetMock;

/** Every request the page sent an engine. */
let asked: Request[];
let questions: Asked[];
let answers: boolean[];
/** What the window's own program was handed. */
let handed: ServerAddInput[];
let unlocks: [string, string][];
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
    return request(req, machine);
  };
  const serverAdd = api.serverAdd.bind(api);
  api.serverAdd = (input) => {
    handed.push({ ...input });
    return serverAdd(input);
  };
  const serverUnlock = api.serverUnlock.bind(api);
  api.serverUnlock = (id, passphrase) => {
    unlocks.push([id, passphrase]);
    return serverUnlock(id, passphrase);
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
  await until(() => store.getState().projectLists[""] !== undefined, "no projects");
  return store;
}

/** The page with the billing API's servers asked for, as its page does. */
async function withServers(without: string | null = null): Promise<Store> {
  const store = await open(without);
  await store.loadServers(API, null);
  return store;
}

const kinds = (key: string) => asked.filter((req) => typeof req === "object" && key in req);
const servers = (store: Store) => store.projectServersOf(store.getState(), API, null) ?? [];
const named = (store: Store, name: string) => servers(store).find((server) => server.name === name);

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

async function section(machine: string | null = null): Promise<string> {
  return drawn(async () => {
    const React = await import("react");
    const { ServersSection } = await import("../components/ProjectServers");
    return React.createElement(ServersSection, { dir: API, machine });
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

const form = (change: Partial<AddForm>): AddForm => ({ ...EMPTY_ADD, name: "worker", host: "worker.example", user: "deploy", ...change });

/** No secret anywhere the page keeps or says things: the requests, the store, the notices, the console. */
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

beforeEach(() => {
  asked = [];
  questions = [];
  answers = [];
  handed = [];
  unlocks = [];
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

describe("a project's Servers", () => {
  it("lists each server with user@host, its note and its state, and offers Add server…", async () => {
    const store = await withServers();
    expect(kinds("servers")).toEqual([{ servers: { project: API } }]);
    const page = text(await section());
    expect(page).toContain("Servers Add server… The AI can run commands on these through Octet. It never sees a key.");
    expect(page).toContain("staging deploy@203.0.113.5 The staging box; the app lives in /srv/billing-api. Ready");
    expect(page).toContain("db-replica readonly@db.internal.example:2222 A copy of the database; nothing here may be changed. Locked Unlock");
    expect(page).toContain("old-box root@198.51.100.23 Its identity changed Forget its identity");
    expect(await section()).toContain('aria-label="Server actions"');
    // Nothing of a key but its public half ever reached the page.
    expect(JSON.stringify(servers(store))).not.toMatch(/PRIVATE KEY/);
  });

  it("adds with a made key: everything to the window's program, nothing to the engine, and its public key shown at once", async () => {
    const store = await withServers();
    const { addFromForm, PublicKeyDialog } = await import("../components/ProjectServers");
    const outcome = await addFromForm(API, form({ note: "Runs the queue." }), false);
    if (!("added" in outcome)) throw new Error(outcome.problem);
    expect(outcome.showKey).toBe(true);
    expect(handed).toEqual([{ project: API, name: "worker", host: "worker.example", port: 22, user: "deploy", note: "Runs the queue.", rule: "ask" }]);
    expect(kinds("server_add")).toEqual([]);
    expect(named(store, "worker")).toMatchObject({ locked: false, unlocked: true });
    expect(text(await section())).toContain("worker deploy@worker.example Runs the queue. Never used yet");
    expect(store.getState().toasts.map((toast) => toast.text)).toContain("Added worker.");
    const dialog = await drawn(async () => {
      const React = await import("react");
      return React.createElement(PublicKeyDialog, { server: outcome.added, onClose: () => undefined });
    });
    expect(text(dialog)).toContain("The public key of worker");
    expect(text(dialog)).toContain(outcome.added.key.public);
    expect(text(dialog)).toContain("Copy");
    expect(text(dialog)).toContain("Put this line into ~/.ssh/authorized_keys of deploy on the server.");
  });

  it("draws Add with both key choices, and a passphrase only behind its switch", async () => {
    await withServers();
    const dialog = await drawn(async () => {
      const React = await import("react");
      const { AddServerDialog } = await import("../components/ProjectServers");
      return React.createElement(AddServerDialog, { dir: API, onClose: () => undefined, onAdded: () => undefined });
    });
    const words = text(dialog);
    for (const label of ["Add a server", "Name", "Address", "Port", "User", "Note", "Ask me", "Every time", "Once per thread", "Key", "Make a new key", "Use a key I have", "Lock it with a passphrase", "Cancel", "Add"]) {
      expect(words, label).toContain(label);
    }
    expect(dialog).toMatch(/placeholder="What it is, for the AI"/);
    expect(dialog).toMatch(/value="22"/);
    expect(dialog).toMatch(/role="switch" aria-checked="false" aria-label="Lock it with a passphrase"/);
    expect(dialog).not.toContain('type="password"');
  });

  it("adds the person's own key file locked with a passphrase, opened at once; nothing secret reaches a request", async () => {
    const store = await withServers();
    const { addFromForm } = await import("../components/ProjectServers");
    const path = await store.pickKeyFile();
    expect(path).toBe("C:\\Users\\sam\\keys\\deploy_ed25519");
    const outcome = await addFromForm(API, form({ key: "file", keyFile: path, lock: true, passphrase: MY_PASSPHRASE, repeat: MY_PASSPHRASE }), false);
    if (!("added" in outcome)) throw new Error(outcome.problem);
    // The person's own key is on the server already: no dialog.
    expect(outcome.showKey).toBe(false);
    expect(handed.at(-1)).toMatchObject({ keyFile: path, passphrase: MY_PASSPHRASE });
    expect(outcome.added).toMatchObject({ locked: true, unlocked: true });
    expect(kinds("server_add")).toEqual([]);
    expect(kinds("server_unlock")).toEqual([]);
    nothingLeaks(store, [MY_PASSPHRASE]);
  });

  it("asks a locked key file's own passphrase, and refuses an RSA key under the file choice", async () => {
    const store = await withServers();
    const { addFromForm } = await import("../components/ProjectServers");
    const locked = form({ key: "file", keyFile: "C:\\Users\\sam\\keys\\locked_ed25519", lock: true, passphrase: MY_PASSPHRASE, repeat: MY_PASSPHRASE });
    expect(await addFromForm(API, locked, false)).toEqual({ problem: KEY_FILE_LOCKED, mustLock: false, fileLocked: true });
    const opened = await addFromForm(API, { ...locked, keyFilePassphrase: FILE_PASSPHRASE }, false);
    expect("added" in opened).toBe(true);
    expect(handed.at(-1)).toMatchObject({ keyFilePassphrase: FILE_PASSPHRASE });
    const rsa = form({ name: "rsa-box", key: "file", keyFile: "C:\\Users\\sam\\.keys\\id_rsa", lock: true, passphrase: MY_PASSPHRASE, repeat: MY_PASSPHRASE });
    expect(await addFromForm(API, rsa, false)).toEqual({ problem: NO_RSA, mustLock: false, fileLocked: false });
    expect(named(store, "rsa-box")).toBeUndefined();
    nothingLeaks(store, [MY_PASSPHRASE, FILE_PASSPHRASE]);
  });

  it("where a key must be locked, refuses an Add without a passphrase with the engine's sentence, then requires one", async () => {
    const store = await withServers();
    pretend().serverKeysLocked(true);
    const { addFromForm } = await import("../components/ProjectServers");
    expect(await addFromForm(API, form({}), false)).toEqual({ problem: NEEDS_PASSPHRASE, mustLock: true, fileLocked: false });
    expect(named(store, "worker")).toBeUndefined();
    // From then on the passphrase is required, switch or not.
    expect(await addFromForm(API, form({ lock: false }), true)).toEqual({ problem: "Type a passphrase for the key.", mustLock: true, fileLocked: false });
    expect(await addFromForm(API, form({ lock: false, passphrase: MY_PASSPHRASE, repeat: "a typo" }), true)).toMatchObject({
      problem: "The two passphrases differ.",
    });
    const outcome = await addFromForm(API, form({ lock: false, passphrase: MY_PASSPHRASE, repeat: MY_PASSPHRASE }), true);
    if (!("added" in outcome)) throw new Error(outcome.problem);
    expect(outcome.added).toMatchObject({ locked: true, unlocked: true });
    // A key file without a passphrase is refused the same way.
    const file = form({ name: "other", key: "file", keyFile: "C:\\Users\\sam\\keys\\deploy_ed25519" });
    expect(await addFromForm(API, file, false)).toMatchObject({ problem: NEEDS_PASSPHRASE, mustLock: true });
    nothingLeaks(store, [MY_PASSPHRASE]);
  });

  it("unlocks through the window's program: a wrong passphrase says so, the right one opens it; Lock now closes it", async () => {
    const store = await withServers();
    expect(await store.unlockServer(API, "srv-db", "not the one")).toBe(WRONG_PASSPHRASE);
    expect(named(store, "db-replica")?.unlocked).toBe(false);
    expect(await store.unlockServer(API, "srv-db", PASSPHRASE)).toBeNull();
    expect(unlocks).toEqual([
      ["srv-db", "not the one"],
      ["srv-db", PASSPHRASE],
    ]);
    expect(named(store, "db-replica")?.unlocked).toBe(true);
    expect(store.getState().toasts.map((toast) => toast.text)).toContain("Unlocked the key of db-replica.");
    // Open now: "Lock now" is in its menu, and it is not "Locked".
    expect(text(await section())).toContain("db-replica readonly@db.internal.example:2222 A copy of the database; nothing here may be changed. Never used yet");
    expect(await store.lockServer(API, null, "srv-db")).toBe(true);
    expect(kinds("server_lock")).toEqual([{ server_lock: { id: "srv-db" } }]);
    expect(named(store, "db-replica")?.unlocked).toBe(false);
    expect(kinds("server_unlock")).toEqual([]);
    nothingLeaks(store, [PASSPHRASE, "not the one"]);
  });

  it("draws Unlock as a password field that remembers nothing", async () => {
    const store = await withServers();
    const html = await drawn(async () => {
      const React = await import("react");
      const { UnlockForm } = await import("../components/ProjectServers");
      return React.createElement(UnlockForm, { server: named(store, "db-replica")!, dir: API, onClose: () => undefined });
    });
    expect(text(html)).toContain("The passphrase of db-replica's key Unlock Cancel");
    expect(html).toMatch(/<input[^>]*type="password"[^>]*autoComplete="off"/);
    expect(html).toMatch(/data-1p-ignore/);
  });

  it("forgets a changed identity after Octet's question; no forgets nothing", async () => {
    const store = await withServers();
    answers = [false];
    expect(await store.askForgetServerIdentity(API, null, "srv-old")).toBe(false);
    expect(kinds("server_forget_host")).toEqual([]);
    answers = [true];
    expect(await store.askForgetServerIdentity(API, null, "srv-old")).toBe(true);
    expect(questions.at(-1)).toMatchObject({
      title: "Forget old-box's identity?",
      body: "The next use shows its new fingerprint and asks again.",
      yes: "Forget",
    });
    expect(kinds("server_forget_host")).toEqual([{ server_forget_host: { id: "srv-old" } }]);
    expect(named(store, "old-box")?.host_key_changed).toBeUndefined();
    expect(text(await section())).toContain("old-box root@198.51.100.23 Ready");
  });

  it("changes only what Change… changed, and says the engine's refusal", async () => {
    const store = await withServers();
    const { changeOf, changeFormOf } = await import("./servers");
    const staging = named(store, "staging")!;
    const planned = changeOf(staging, { ...changeFormOf(staging), host: "198.51.100.7", rule: "thread" });
    if (!("change" in planned)) throw new Error(planned.problem);
    expect(await store.changeServer(API, null, "srv-staging", planned.change)).toBeNull();
    expect(kinds("server_set")).toEqual([{ server_set: { id: "srv-staging", host: "198.51.100.7", rule: "thread" } }]);
    expect(named(store, "staging")).toMatchObject({ host: "198.51.100.7", rule: "thread" });
    expect(await store.changeServer(API, null, "srv-staging", { name: "my box" })).toBe("A server's name is 1 to 40 letters, digits, - and _.");
    // Nothing changed: nothing sent.
    expect(await store.changeServer(API, null, "srv-staging", {})).toBeNull();
    expect(kinds("server_set")).toHaveLength(2);
    const changing = await drawn(async () => {
      const React = await import("react");
      const { ChangeServerForm } = await import("../components/ProjectServers");
      return React.createElement(ChangeServerForm, { server: named(store, "staging")!, dir: API, machine: null, onClose: () => undefined });
    });
    expect(changing).toMatch(/value="198.51.100.7"/);
    expect(text(changing)).toContain("Ask me Every time Once per thread Save Cancel");
  });

  it("removes a server and its key after Octet's question", async () => {
    const store = await withServers();
    answers = [false];
    expect(await store.askRemoveServer(API, null, "srv-staging")).toBe(false);
    expect(kinds("server_remove")).toEqual([]);
    answers = [true];
    expect(await store.askRemoveServer(API, null, "srv-staging")).toBe(true);
    expect(questions.at(-1)).toMatchObject({
      title: "Remove staging?",
      body: "Its key is deleted from this computer. The server itself is not touched.",
      yes: "Remove",
      destroys: true,
    });
    expect(kinds("server_remove")).toEqual([{ server_remove: { id: "srv-staging" } }]);
    expect(named(store, "staging")).toBeUndefined();
  });
});

describe("the question a use raises", () => {
  async function asking(store: Store, first = false): Promise<string> {
    store.selectThread("t15");
    await until(() => store.getState().transcripts.t15 !== undefined, "the thread never opened");
    const id = first ? "octet-server-mock2" : "octet-server-mock1";
    pretend().serverAsks("t15", first);
    await until(() => store.getState().transcripts.t15?.pending.includes(id) === true, "the question never came");
    return id;
  }
  const thread = (store: Store) => store.getState().threads.t15!;

  it("is the thread's card: Run on staging, user@host, the command whole; allowed, the AI's call runs", async () => {
    const store = await open();
    const id = await asking(store);
    await until(() => thread(store).meta.status === "waiting_approval", "the thread never waited");
    const card = await transcriptOf(thread(store), null, store);
    const words = text(card);
    expect(words).toContain("Run on staging deploy@203.0.113.5 cd /srv/billing-api && git pull && systemctl restart billing-api Allow Deny");
    expect(words).not.toContain("Allow for this thread");
    expect(words).not.toContain("First time");
    expect(card).toMatch(/<pre class="approval-script" tabindex="0"/);
    store.approve("t15", id, "allow");
    await until(() => kinds("approve").length > 0, "never answered");
    expect(kinds("approve")).toEqual([{ approve: { thread: "t15", approval_id: id, decision: "allow" } }]);
    await until(
      () => store.getState().transcripts.t15!.items.some((item) => item.type === "tool" && item.server !== undefined && item.result !== null),
      "the use never ended",
    );
  });

  it("says the server's fingerprint the first time", async () => {
    const store = await open();
    await asking(store, true);
    const words = text(await transcriptOf(thread(store), null, store));
    expect(words).toContain("Run on worker deploy@198.51.100.40 df -h / && uptime First time connecting. The server's fingerprint is SHA256:Qm4Lr8Tz1Xc6Vb3Nk9Hd2Sf5Wg0Ja7Pe4Yu1Io8Rt3E Allow Deny");
  });

  it("denied: the AI is told no, and the line says why", async () => {
    const store = await open();
    const id = await asking(store);
    store.approve("t15", id, "deny");
    await until(
      () => store.getState().transcripts.t15!.items.some((item) => item.type === "tool" && item.server !== undefined && item.result?.isError === true),
      "the refusal never came",
    );
    const words = text(await transcriptOf(thread(store), null, store));
    expect(words).toContain("Not run on staging cd /srv/billing-api && git pull && systemctl restart billing-api");
    expect(words).toContain("The user said no.");
    expect(words).toContain("Denied Run a command on staging (deploy@203.0.113.5)");
  });

  it("cannot be answered on a device that may only look", async () => {
    const store = await open();
    await asking(store);
    const card = await transcriptOf(thread(store), null, store, false);
    expect(text(card)).toContain("It has to be answered on a device that may do more than look.");
    expect(card).toMatch(/<div class="approval-actions" hidden="">/);
  });

  it("shows a use that ran as Ran on <name>, with how it ended and what it printed", async () => {
    const store = await open();
    const running: ThreadSnapshot = { ...store.getState().threads.t15!, meta: { ...store.getState().threads.t15!.meta, status: "running" } };
    const events = [
      { seq: 1, ts: "2026-12-03T10:00:00Z", kind: { type: "user_message", text: "Deploy it" } },
      { seq: 2, ts: "2026-12-03T10:00:01Z", kind: { type: "turn_started", target: { provider: "claude", model: "opus" } } },
      { seq: 3, ts: "2026-12-03T10:00:02Z", kind: { type: "tool_call", id: "c1", name: "mcp__octet__server_run", input: { server: "staging", command: "uptime" } } },
      {
        seq: 4,
        ts: "2026-12-03T10:00:03Z",
        kind: { type: "tool_result", id: "c1", output: JSON.stringify({ exit_code: 0, stdout: " 10:00 up 3 days", stderr: "", cut: false, timed_out: false }) },
      },
    ] as OctetEvent[];
    const words = text(await transcriptOf(running, events, store));
    expect(words).toContain("Ran on staging uptime");
    expect(words).not.toContain("mcp__octet__server_run");
  });
});

describe("an engine without project_servers", () => {
  it("shows none of it: nothing asked", async () => {
    const store = await withServers("project_servers");
    await tick(50);
    expect(store.hasServers(store.getState(), null)).toBe(false);
    expect(kinds("servers")).toEqual([]);
    expect(store.projectServersOf(store.getState(), API, null)).toBeUndefined();
    expect(await section()).toBe("");
  });
});

describe("a device that may only look", () => {
  it("sees the rows and their states, and no controls", async () => {
    const store = await withServers();
    pretend().rights("look");
    await until(() => store.getState().connect?.rights === "look", "the rights never came");
    const html = await section();
    const words = text(html);
    expect(words).toContain("staging deploy@203.0.113.5");
    expect(words).toContain("Locked");
    expect(words).toContain("Its identity changed");
    expect(words).not.toContain("Add server…");
    expect(words).not.toContain("Unlock");
    expect(words).not.toContain("Forget its identity");
    expect(words).not.toContain("octet server");
    expect(html).not.toContain("Server actions");
  });
});

describe("a project whose servers are kept on another computer", () => {
  it("on the phone, the PC's project: the rows, no Add form but the command to type there, Unlock says where, and the rest works", async () => {
    const page = await openPhone("?phone");
    const store = page.store as Store;
    const { MOCK_THIS_PC } = await import("./mock");
    const pc = MOCK_THIS_PC;
    const computer = store.serversComputer(store.getState(), pc);
    expect(computer).toBe("PC");
    expect(store.serversHere(pc)).toBe(false);
    expect(store.hasServers(store.getState(), pc)).toBe(true);
    await store.loadServers(API, pc);
    expect(page.asked.filter(({ req }) => typeof req === "object" && "servers" in req)).toEqual([{ req: { servers: { project: API } }, machine: pc }]);
    const list = () => store.projectServersOf(store.getState(), API, pc) ?? [];
    expect(list().map((server) => server.name)).toEqual(["staging", "db-replica", "old-box"]);
    const html = await section(pc);
    const words = text(html);
    expect(words).toContain(`Add servers on PC: octet server add "${API}" <name> --host <host> --user <user>`);
    expect(words).not.toContain("Add server…");
    expect(words).toContain("db-replica readonly@db.internal.example:2222");
    // Unlock is offered, and opens the command to type on the PC (no password field on this device).
    expect(words).toContain("Locked Unlock");
    expect(html).not.toContain('type="password"');
    // (What the row shows when Unlock is pressed here; the drawing is first paint only, so the words are checked.)
    const { unlockCommand, unlockElsewhere } = await import("./servers");
    expect(`${unlockElsewhere(computer)} ${unlockCommand(API, "db-replica")}`).toBe(`Unlock it on PC: octet server unlock "${API}" db-replica`);
    // What needs no secret works from here: Lock now, Forget its identity, Remove (from the PC).
    const seen = new Set<number>();
    const posed: Asked[] = [];
    store.subscribeStore(() => {
      const shown = store.getState().asking;
      if (shown === null || seen.has(shown.id)) return;
      seen.add(shown.id);
      posed.push(shown);
      queueMicrotask(() => store.answerQuestion(shown.id, { yes: true, checked: false }));
    });
    expect(await store.askForgetServerIdentity(API, pc, "srv-old")).toBe(true);
    expect(await store.askRemoveServer(API, pc, "srv-staging")).toBe(true);
    expect(posed.at(-1)?.body).toBe("Its key is deleted from PC. The server itself is not touched.");
    expect(page.asked.filter(({ req }) => typeof req === "object" && ("server_forget_host" in req || "server_remove" in req))).toEqual([
      { req: { server_forget_host: { id: "srv-old" } }, machine: pc },
      { req: { server_remove: { id: "srv-staging" } }, machine: pc },
    ]);
    expect(list().map((server) => server.name)).toEqual(["db-replica", "old-box"]);
    // The phone's program has no server commands at all: the page never asks it for one.
    expect([...page.used].filter((name) => /server|KeyFile/i.test(name))).toEqual([]);
  });
});
