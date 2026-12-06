// Signing in without a console window, against the stand-in: Cursor's own
// sign-in screen runs in a terminal inside the dialog (it goes through, it
// does not, it is closed), Antigravity signs in without a code at this
// computer and turns into the code way when it cannot, its code way is
// followed (a refused code, then a good one; signed in again, its one account
// stays), and an engine from before the in-dialog screen still gets the
// window of its own.

import { describe, expect, it } from "vitest";

import { kindOf, openWithOthers, tick, until } from "./others.fixture";
import type { Request } from "./types";

type SignInTerminal = Extract<Request, { sign_in_terminal: unknown }>["sign_in_terminal"];

/** Open the page and count the times the program was asked to open a console window. */
async function open() {
  let windows = 0;
  const page = await openWithOthers((api) => {
    api.signIn = async () => {
      windows += 1;
    };
  });
  return { ...page, windows: () => windows };
}

describe("a program's own sign-in screen in the dialog", () => {
  it("runs Cursor's sign-in in a terminal of the dialog; it goes through, the list is read again, and the dialog closes", async () => {
    const { store, asked, windows } = await open();
    asked.length = 0;
    void store.signIn("cursor");
    await until(() => store.getState().signIn?.screen?.terminal != null, "the sign-in screen never opened");
    const flow = store.getState().signIn!;
    expect(flow.name).toBe("Cursor");
    expect(flow.step).toBeNull();
    const opened = asked.filter((entry) => kindOf(entry.req) === "sign_in_terminal");
    expect(opened.map((entry) => entry.machine)).toEqual([null]);
    expect((opened[0]!.req as { sign_in_terminal: SignInTerminal }).sign_in_terminal.provider).toBe("cursor");
    // No console window, and no thread got a terminal.
    expect(windows()).toBe(0);
    expect(Object.values(store.getState().terminals).flat()).toEqual([]);

    const id = flow.screen!.terminal!;
    const followed = await store.followTerminal(id);
    expect(followed).not.toBeNull();
    asked.length = 0;
    store.typeInTerminal(id, "y\r");
    await until(() => store.getState().signIn?.screen?.ended != null, "the end never came");
    expect(store.getState().signIn!.screen!.ended).toEqual({ ok: true, code: 0 });
    await until(() => asked.some((entry) => entry.req === "account_list"), "the account list was never read again");
    // "Signed in." for a moment, then the dialog closes by itself.
    await tick(store.SIGNED_IN_SHOWN_MS + 100);
    expect(store.getState().signIn).toBeNull();
    expect(windows()).toBe(0);
  });

  it("keeps what it said when it does not go through, and Try again starts a fresh one", async () => {
    const { store, asked } = await open();
    void store.signIn("cursor");
    await until(() => store.getState().signIn?.screen?.terminal != null, "the sign-in screen never opened");
    const first = store.getState().signIn!.screen!.terminal!;
    await store.followTerminal(first);
    store.typeInTerminal(first, "n\r");
    await until(() => store.getState().signIn?.screen?.ended != null, "the end never came");
    expect(store.getState().signIn!.screen!.ended).toEqual({ ok: false, code: 1 });
    // It stays open, to be read.
    await tick(store.SIGNED_IN_SHOWN_MS + 100);
    expect(store.getState().signIn?.screen?.terminal).toBe(first);
    asked.length = 0;
    void store.signInScreen("cursor");
    await until(() => (store.getState().signIn?.screen?.terminal ?? first) !== first, "no fresh screen opened");
    expect(store.getState().signIn!.screen!.ended).toBeNull();
    // The first one had ended: it is not closed a second time.
    expect(asked.some((entry) => kindOf(entry.req) === "terminal_close")).toBe(false);
  });

  it("ends the program when the dialog is closed", async () => {
    const { store, asked } = await open();
    void store.signIn("cursor");
    await until(() => store.getState().signIn?.screen?.terminal != null, "the sign-in screen never opened");
    const id = store.getState().signIn!.screen!.terminal!;
    asked.length = 0;
    store.cancelSignIn();
    expect(store.getState().signIn).toBeNull();
    await until(() => asked.some((entry) => kindOf(entry.req) === "terminal_close"), "the program was never ended");
    expect(asked.find((entry) => kindOf(entry.req) === "terminal_close")!.req).toEqual({ terminal_close: { id } });
  });

  it("closes a screen whose dialog was closed before the engine answered", async () => {
    const { store, asked } = await open();
    asked.length = 0;
    void store.signIn("cursor");
    await until(() => store.getState().signIn?.screen != null, "the dialog never opened");
    store.cancelSignIn();
    await until(() => asked.some((entry) => kindOf(entry.req) === "terminal_close"), "the late screen was never closed");
    expect(store.getState().signIn).toBeNull();
  });

  it("opens the program's window of its own with an engine from before the in-dialog screen", async () => {
    const { store, windows } = await open();
    (globalThis as unknown as { octetMock: { without(name: string | null): string } }).octetMock.without("sign_in_terminal");
    await until(() => store.getState().capabilities !== null && !store.getState().capabilities!.includes("sign_in_terminal"), "the engine never changed");
    await until(() => store.getState().phase === "ready", "the page never came back");
    await store.signIn("cursor");
    expect(windows()).toBe(1);
    expect(store.getState().signIn).toBeNull();
  });
});

/** How the preview's Antigravity signs in without a code (see the mock's `agyBrowser`). */
function agyBrowser(how: "goes" | "no_browser" | "older" | "later") {
  (globalThis as unknown as { octetMock: { agyBrowser(how: string): string } }).octetMock.agyBrowser(how);
}

type SignInStart = Extract<Request, { sign_in_start: unknown }>["sign_in_start"];

describe("Antigravity's sign-in without a code", () => {
  it("asks for it at this computer: the browser opens, nothing to paste, and the dialog closes by itself", async () => {
    const { store, asked, windows } = await open();
    agyBrowser("goes");
    asked.length = 0;
    void store.signIn("antigravity");
    await until(() => store.getState().signIn?.step != null, "the sign-in never started");
    const started = asked.find((entry) => kindOf(entry.req) === "sign_in_start")!;
    expect((started.req as { sign_in_start: SignInStart }).sign_in_start).toMatchObject({ provider: "antigravity", device: false, code_free: true });
    const step = store.getState().signIn!.step!;
    expect(step.opened).toBe(true);
    expect(step.wants_code ?? false).toBe(false);
    expect(step.address ?? null).toBeNull();
    await until(() => store.getState().signIn === null, "the dialog never closed");
    expect(store.getState().accounts.filter((account) => account.provider === "antigravity")).toHaveLength(1);
    expect(asked.some((entry) => kindOf(entry.req) === "sign_in_code")).toBe(false);
    expect(windows()).toBe(0);
  });

  it("does not ask for it from another device", async () => {
    const { store, asked } = await open();
    asked.length = 0;
    void store.signIn("antigravity", true);
    await until(() => store.getState().signIn?.step != null, "the sign-in never started");
    const started = asked.find((entry) => kindOf(entry.req) === "sign_in_start")!;
    expect("code_free" in (started.req as { sign_in_start: SignInStart }).sign_in_start).toBe(false);
    expect(store.getState().signIn!.step!.wants_code).toBe(true);
    store.cancelSignIn();
  });

  it("turns into the code way when the program is refused after a moment, and a good code goes through", async () => {
    const { store } = await open();
    agyBrowser("later");
    void store.signIn("antigravity");
    await until(() => store.getState().signIn?.step != null, "the sign-in never started");
    const id = store.getState().signIn!.step!.id;
    expect(store.getState().signIn!.step!.why_code ?? null).toBeNull();
    await until(() => store.getState().signIn?.step?.why_code != null, "it never turned into the code way");
    const turned = store.getState().signIn!.step!;
    expect(turned.id).toBe(id);
    expect(turned.why_code).toBe("Antigravity could not open a browser here, so it gives a code instead.");
    expect(turned.wants_code).toBe(true);
    expect(turned.opened).toBe(false);
    await store.sendSignInCode("good");
    await until(() => store.getState().signIn === null, "the dialog never closed");
    expect(store.getState().accounts.filter((account) => account.provider === "antigravity")).toHaveLength(1);
    agyBrowser("goes");
  });
});

describe("Antigravity's followed sign-in", () => {
  it("shows Google's page, hands on the code, says a refusal, and keeps its one account when signed in again", async () => {
    const { store, asked, windows } = await open();
    // A version that cannot sign in without a code: the code way, saying why.
    agyBrowser("older");
    const antigravity = () => store.getState().accounts.filter((account) => account.provider === "antigravity");
    expect(antigravity()).toEqual([]);
    void store.signIn("antigravity");
    await until(() => store.getState().signIn?.step != null, "the sign-in never started");
    const step = store.getState().signIn!.step!;
    expect(step.address).toMatch(/^https:\/\/accounts\.google\.com\//);
    expect(step.opened).toBe(true);
    expect(step.ends_with_code).toBe(true);
    expect(step.wants_code).toBe(true);
    expect(step.why_code).toBe("This version of Antigravity cannot sign in without a code, so it gives a code instead.");

    // A code Google does not take: said, with "Try again".
    await store.sendSignInCode("made-up");
    await until(() => store.getState().signIn?.problem != null, "the refusal was never said");
    expect(store.getState().signIn!.problem).toMatch(/^Antigravity did not finish signing in\. It said: couldn't log in/);
    expect(store.getState().signIn!.problem).not.toContain("made-up");

    // Again, from another device, with a good code.
    void store.signIn("antigravity", true);
    await until(() => store.getState().signIn?.step != null && store.getState().signIn!.problem === null, "the second sign-in never started");
    expect(store.getState().signIn!.step!.opened).toBe(false);
    asked.length = 0;
    await store.sendSignInCode("good");
    expect(asked.filter((entry) => kindOf(entry.req) === "sign_in_code").map((entry) => entry.req)).toHaveLength(1);
    await until(() => store.getState().signIn === null, "the dialog never closed");
    await until(() => antigravity().length === 1, "the account never came");
    const id = antigravity()[0]!.id;

    // Signed in again (its sign-in ran out, say): the same one account.
    void store.signIn("antigravity");
    await until(() => store.getState().signIn?.step != null, "the third sign-in never started");
    await store.sendSignInCode("good");
    await until(() => store.getState().signIn === null, "the dialog never closed");
    expect(antigravity().map((account) => account.id)).toEqual([id]);
    expect(windows()).toBe(0);
    // (Three sign-ins, each answered after a moment, as an engine does.)
  }, 20_000);

  it("says so when the program said it went through but nobody is signed in", async () => {
    const { store } = await open();
    agyBrowser("no_browser");
    void store.signIn("antigravity");
    await until(() => store.getState().signIn?.step != null, "the sign-in never started");
    expect(store.getState().signIn!.step!.why_code).toBe("Antigravity could not open a browser here, so it gives a code instead.");
    expect(store.getState().signIn!.step!.opened).toBe(false);
    await store.sendSignInCode("nobody");
    await until(() => store.getState().signIn?.problem != null, "nothing was said");
    expect(store.getState().signIn!.problem).toBe(
      "Antigravity said the sign-in went through, but nobody is signed in to it on this computer, so no account was added.",
    );
  });
});
