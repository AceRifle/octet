// What a computer lacks of the user's subscriptions, and signing it in: the
// lists per computer and for this one, the notices that change them, Sign in
// to the right computer with the subscription's id, the code handed on, the
// entry gone when it is done, a note shown, no buttons for a device that may
// only look, and the "Set up … like your other computers" card that stays
// closed. Against the stand-in (Server on, Laptop off, Workshop closed).

import { describe, expect, it } from "vitest";

import {
  answersItself,
  maySignInThere,
  missingLead,
  setUpWanted,
  signedInAgain,
  signedInWords,
  signInTitle,
  signsItself,
  subscriptionWords,
  whereWords,
} from "./elsewhere";
import { kindOf, openWithOthers, switches, tick, until } from "./others.fixture";
import type { Account, Request } from "./types";

const PROGRAMS = [
  { id: "claude", name: "Claude Code" },
  { id: "codex", name: "Codex" },
];

type SignInStart = Extract<Request, { sign_in_start: unknown }>["sign_in_start"];

describe("the words", () => {
  it("names a subscription by its program and its own name", () => {
    expect(subscriptionWords("claude", "Work", PROGRAMS)).toBe("Claude Code (Work)");
    expect(subscriptionWords("codex", "Server (Codex)", PROGRAMS)).toBe("Server (Codex)");
    expect(subscriptionWords("codex", "", PROGRAMS)).toBe("Codex");
  });

  it("says what a computer is signed in to, and leaves API keys out", () => {
    const account = (id: string, provider: string, label: string, kind: Account["kind"] = "subscription") =>
      ({ id, provider, label, kind }) as Account;
    expect(signedInWords([account("a", "claude", "Work"), account("b", "codex", "Codex"), account("k", "openrouter", "Key", "api_key")], PROGRAMS)).toBe(
      "Signed in to: Claude Code (Work), Codex",
    );
    expect(signedInWords([account("k", "openrouter", "Key", "api_key")], PROGRAMS)).toBe("Not signed in to any subscription yet.");
    expect(missingLead("Server")).toBe("Not signed in on Server:");
  });

  it("says once that the other computer signs in itself, and nothing is copied", () => {
    expect(signsItself("Server", "Claude Code")).toBe(
      "Server signs in itself, on Claude Code's own page. Nothing of your sign-in on this computer is copied.",
    );
    expect(signInTitle("Claude Code", "Server")).toBe("Sign Server in to Claude Code");
    expect(signInTitle("Claude Code", null)).toBe("Sign in to Claude Code");
    // Nothing a person reads says a login goes from one computer to another.
    for (const text of [signsItself("Server", "Codex"), missingLead("Server")]) expect(text).not.toMatch(/\b(copied to|shared|sent|moved)\b/i);
  });

  it("offers Sign in only to a device that may do everything", () => {
    expect(maySignInThere("everything")).toBe(true);
    expect(maySignInThere("look")).toBe(false);
  });

  it("says when an account was signed in again, here or on another computer", () => {
    expect(signedInAgain("Claude Code", "Personal", null)).toBe('Signed in again: Claude Code account "Personal".');
    expect(signedInAgain("Claude Code", "Work", "Server")).toBe('Server is signed in to Claude Code again ("Work").');
  });
});

describe("what each computer lacks", () => {
  it("is asked of this computer and of every computer that answers itself, and not of one read from Connect's copy", async () => {
    const { store, mock, asked } = await openWithOthers();
    await until(() => store.getState().elsewhere !== null, "this computer was never asked");
    await until(() => store.getState().machines[mock.MOCK_SERVER]!.elsewhere !== null, "Server was never asked");
    const askedOf = asked.filter((entry) => kindOf(entry.req) === "accounts_elsewhere").map((entry) => entry.machine);
    expect(askedOf).toContain(null);
    expect(askedOf).toContain(mock.MOCK_SERVER);
    expect(askedOf).not.toContain(mock.MOCK_LAPTOP);
    expect(askedOf).not.toContain(mock.MOCK_WORKSHOP);

    const state = store.getState();
    // This computer: what Server and Laptop have, and it does not.
    expect(state.elsewhere!.map((entry) => entry.account)).toEqual(["sa2", "la1"]);
    // Server: the work subscription of this computer.
    const server = state.machines[mock.MOCK_SERVER]!;
    expect(server.elsewhere!.map((entry) => [entry.provider, entry.label, entry.account])).toEqual([["claude", "Work", "a2"]]);
    const nameOf = (device: string) => (device === mock.MOCK_THIS_PC ? "this computer" : (state.machines[device]?.name ?? device));
    expect(whereWords(server.elsewhere![0]!, nameOf)).toBe("signed in on this computer");
    expect(signedInWords(server.accounts, PROGRAMS)).toBe("Signed in to: Claude Code (Server), Server (Codex)");
    // Laptop is off: it says nothing, and its card is not offered.
    expect(state.machines[mock.MOCK_LAPTOP]!.elsewhere).toBeNull();
    expect(answersItself(state.machines[mock.MOCK_LAPTOP]!)).toBe(false);
    expect(setUpWanted(state.machines, state.setUpClosed).map((machine) => machine.id)).toEqual([mock.MOCK_SERVER]);
  });

  it("signs Server in on its own: the sign-in goes to Server with the subscription's id, the code is handed on, and the entry goes", async () => {
    const { store, mock, asked } = await openWithOthers();
    await until(() => (store.getState().machines[mock.MOCK_SERVER]!.elsewhere?.length ?? 0) === 1, "Server's list never came");
    asked.length = 0;
    void store.signIn("claude", true, { machine: mock.MOCK_SERVER, account: "a2" });
    await until(() => store.getState().signIn?.step != null, "Server's sign-in never started");
    const started = asked.filter((entry) => kindOf(entry.req) === "sign_in_start");
    expect(started.map((entry) => entry.machine)).toEqual([mock.MOCK_SERVER]);
    expect((started[0]!.req as { sign_in_start: SignInStart }).sign_in_start).toMatchObject({ provider: "claude", device: true, account: "a2" });
    const flow = store.getState().signIn!;
    expect(flow.machine).toBe(mock.MOCK_SERVER);
    expect(flow.where).toBe("Server");
    // The page of the service is opened on this device: Server opens nothing.
    expect(flow.step!.opened).not.toBe(true);
    expect(flow.step!.address).toMatch(/^https:\/\/claude\.example\//);

    // A code that is not whole is said back, by Server.
    await store.sendSignInCode("half-a-code");
    await until(() => store.getState().signIn?.said != null, "Server never answered the code");
    expect(store.getState().signIn!.said).toMatch(/full code/);

    asked.length = 0;
    await store.sendSignInCode("good");
    expect(asked.filter((entry) => kindOf(entry.req) === "sign_in_code").map((entry) => entry.machine)).toEqual([mock.MOCK_SERVER]);
    expect(asked.filter((entry) => kindOf(entry.req) === "sign_in_code").map((entry) => entry.machine)).not.toContain(null);
    await until(() => store.getState().signIn === null, "the dialog never closed");
    const state = store.getState();
    expect(state.toasts.at(-1)?.text).toBe('Server is signed in to Claude Code now ("Work").');
    expect(state.machines[mock.MOCK_SERVER]!.elsewhere).toEqual([]);
    expect(state.machines[mock.MOCK_SERVER]!.accounts.map((account) => account.id)).toContain("a2");
    // Nothing is missing there any more: no card.
    expect(setUpWanted(state.machines, state.setUpClosed)).toEqual([]);
    // Nothing of this computer's sign-ins was asked for, or sent anywhere.
    expect(asked.some((entry) => entry.machine === null && kindOf(entry.req).startsWith("sign_in"))).toBe(false);
  });

  it("keeps the dialog open to say how it went when Server signed in as somebody else", async () => {
    const { store, mock } = await openWithOthers();
    await until(() => (store.getState().machines[mock.MOCK_SERVER]!.elsewhere?.length ?? 0) === 1, "Server's list never came");
    void store.signIn("claude", true, { machine: mock.MOCK_SERVER, account: "a2" });
    await until(() => store.getState().signIn?.step != null, "Server's sign-in never started");
    await store.sendSignInCode("the-other-person");
    await until(() => (store.getState().signIn?.note ?? null) !== null, "no note was shown");
    expect(store.getState().signIn!.note).toMatch(
      /^Server signed in as sam@example\.com \(max\), not as sam@work\.example \(team\) as on .+, so it was added there as an account of its own\.$/,
    );
    expect(store.getState().signIn!.note).not.toContain("[object");
    // Still open, without a spinner or a code box: only Close.
    expect(store.getState().signIn!.problem).toBeNull();
    store.cancelSignIn();
    expect(store.getState().signIn).toBeNull();
  });

  it("signs this computer in to a subscription of the others, with its id, and the notice takes it off the list", async () => {
    const { store, asked } = await openWithOthers();
    await until(() => (store.getState().elsewhere?.length ?? 0) === 2, "this computer's list never came");
    asked.length = 0;
    void store.signIn("codex", false, { account: "sa2" });
    await until(() => store.getState().signIn?.step != null, "the sign-in never started");
    const started = asked.filter((entry) => kindOf(entry.req) === "sign_in_start");
    expect(started.map((entry) => entry.machine)).toEqual([null]);
    expect((started[0]!.req as { sign_in_start: SignInStart }).sign_in_start).toMatchObject({ provider: "codex", account: "sa2" });
    await store.sendSignInCode("good");
    await until(() => store.getState().signIn === null, "the dialog never closed");
    await until(() => store.getState().elsewhere!.length === 1, "the notice never came");
    expect(store.getState().elsewhere!.map((entry) => entry.account)).toEqual(["la1"]);
    expect(store.getState().accounts.map((account) => account.id)).toContain("sa2");
  });

  it("shows a device that may only look the lists, and no Sign in", async () => {
    const { store, mock } = await openWithOthers();
    switches().rights("look");
    await until(() => store.getState().connect?.rights === "look", "the rights never changed");
    await until(() => (store.getState().machines[mock.MOCK_SERVER]!.elsewhere?.length ?? 0) === 1, "Server's list is gone");
    expect(maySignInThere(store.getState().connect!.rights)).toBe(false);
    // The card is still shown (without buttons).
    expect(setUpWanted(store.getState().machines, store.getState().setUpClosed).map((machine) => machine.id)).toEqual([mock.MOCK_SERVER]);
  });

  it("shows the card once: closed, it stays closed, also when Server comes back", async () => {
    const { store, mock } = await openWithOthers();
    await until(() => (store.getState().machines[mock.MOCK_SERVER]!.elsewhere?.length ?? 0) === 1, "Server's list never came");
    expect(setUpWanted(store.getState().machines, store.getState().setUpClosed)).toHaveLength(1);
    store.closeSetUp(mock.MOCK_SERVER);
    expect(setUpWanted(store.getState().machines, store.getState().setUpClosed)).toEqual([]);
    expect(JSON.parse(localStorage.getItem("octet.setUpClosed") ?? "[]")).toEqual([mock.MOCK_SERVER]);

    switches().server("off");
    await until(() => !answersItself(store.getState().machines[mock.MOCK_SERVER]!), "Server never went off");
    switches().server("on");
    await until(() => answersItself(store.getState().machines[mock.MOCK_SERVER]!), "Server never came back");
    await tick(100);
    expect(store.getState().machines[mock.MOCK_SERVER]!.elsewhere?.length).toBe(1);
    expect(setUpWanted(store.getState().machines, store.getState().setUpClosed)).toEqual([]);
    // The list in Settings → Connect still says what is missing.
    expect(store.getState().machines[mock.MOCK_SERVER]!.elsewhere![0]!.account).toBe("a2");
  });
});
