import { describe, expect, it } from "vitest";

import {
  accountsFoot,
  offersOwnSignIn,
  ownScreenLink,
  sameSignIn,
  showsSignInScreen,
  signInScreenWords,
  signInWords,
  signsInHere,
} from "./signin";
import type { SignInStep } from "./types";

const step = (more: Partial<SignInStep>): SignInStep => ({ id: "s1", provider: "claude", ...more });

describe("where a sign-in happens", () => {
  it("is in the app only for a program that says so and an engine that can", () => {
    expect(signsInHere({ guided_sign_in: true }, ["terminals", "sign_in"])).toBe(true);
    // An engine that does not list it (an older one on another machine).
    expect(signsInHere({ guided_sign_in: true }, ["terminals"])).toBe(false);
    // Not known yet what the engine can do.
    expect(signsInHere({ guided_sign_in: true }, null)).toBe(false);
    // A program whose sign-in was never followed for real, or an older app that does not say.
    expect(signsInHere({ guided_sign_in: false }, ["sign_in"])).toBe(false);
    expect(signsInHere({}, ["sign_in"])).toBe(false);
  });
});

describe("what the sign-in dialog says", () => {
  it("leaves the browser to the provider's program and keeps the code way open", () => {
    const words = signInWords(
      step({ opened: true, wants_code: true, address: "https://vendor.example/a?code=true" }),
      "Claude Code",
    );
    expect(words.lead).toMatch(/^Your browser has opened\./);
    expect(words.address?.url).toBe("https://vendor.example/a?code=true");
    expect(words.address?.lead).toMatch(/another device/);
    expect(words.wantsCode).toBe(true);
    expect(words.code).toBeNull();
  });

  it("shows the address for this computer when that is all there is", () => {
    const words = signInWords(step({ provider: "codex", opened: true, local_address: "https://vendor.example/b" }), "Codex");
    expect(words.address).toEqual({ lead: "If no browser opened, open this page on this computer.", url: "https://vendor.example/b" });
    expect(words.wantsCode).toBe(false);
    // Nothing but "the browser has opened".
    expect(signInWords(step({ opened: true }), "Codex").address).toBeNull();
  });

  it("shows a page and a code to type in there", () => {
    const words = signInWords(
      step({ provider: "codex", address: "https://vendor.example/device", show_code: "ABCD-12345" }),
      "Codex",
    );
    expect(words.lead).toMatch(/^Open this page on any device and sign in to Codex\./);
    expect(words.code).toBe("ABCD-12345");
    expect(words.address?.url).toBe("https://vendor.example/device");
    expect(words.wantsCode).toBe(false);
  });

  it("asks for the code the page shows when nobody is at the machine", () => {
    const words = signInWords(
      step({ address: "https://vendor.example/a", local_address: "https://vendor.example/local", wants_code: true }),
      "Claude Code",
    );
    expect(words.lead).toMatch(/paste the code below/);
    // The address for the machine itself is of no use to somebody elsewhere.
    expect(words.address?.url).toBe("https://vendor.example/a");
    expect(words.wantsCode).toBe(true);
    expect(signInWords(step({ address: "https://vendor.example/a" }), "Claude Code").wantsCode).toBe(false);
  });

  it("tells Antigravity's sign-in from the others: the page ends with a code to paste back", () => {
    const google = "https://accounts.google.com/o/oauth2/auth?client_id=x";
    // At this computer: its browser has opened; the code box; the page for another device.
    const here = signInWords(step({ provider: "antigravity", opened: true, wants_code: true, ends_with_code: true, address: google }), "Antigravity");
    expect(here.lead).toBe("Your browser has opened. Sign in to Antigravity there; the page then shows a code: paste it below.");
    expect(here.lead).not.toMatch(/closes by itself/);
    expect(here.address).toEqual({ lead: "Signing in on another device? Open this page there instead.", url: google });
    expect(here.wantsCode).toBe(true);
    expect(here.code).toBeNull();
    // On another device: the page, and the code box.
    const there = signInWords(step({ provider: "antigravity", wants_code: true, ends_with_code: true, address: google }), "Antigravity");
    expect(there.lead).toBe("Open this page on any device and sign in to Antigravity. The page then shows a code: paste it below.");
    expect(there.address).toEqual({ lead: "The page", url: google });
    expect(there.wantsCode).toBe(true);
    // Claude Code's says what it said before.
    expect(signInWords(step({ opened: true, wants_code: true, address: google }), "Claude Code").lead).toMatch(/closes by itself/);
  });

  it("signs Antigravity in without a code at this computer: nothing to paste", () => {
    const words = signInWords(step({ provider: "antigravity", opened: true }), "Antigravity");
    expect(words.lead).toBe("Your browser has opened. Sign in to Antigravity there; this closes by itself when it is done.");
    expect(words.wantsCode).toBe(false);
    expect(words.code).toBeNull();
    expect(words.address).toBeNull();
    expect(words.why).toBeNull();
    // The page its program printed, for when no browser opened: on this computer only.
    const page = "https://accounts.google.com/o/oauth2/v2/auth?client_id=x&redirect_uri=http%3A%2F%2F127.0.0.1%3A5%2F";
    const shown = signInWords(step({ provider: "antigravity", opened: true, local_address: page }), "Antigravity");
    expect(shown.address).toEqual({ lead: "If no browser opened, open this page on this computer.", url: page });
    expect(shown.wantsCode).toBe(false);
    // Another program that opened the browser says what it said before.
    expect(signInWords(step({ provider: "codex", opened: true }), "Codex").lead).toBe(
      "Your browser has opened. Approve the sign-in there; this closes by itself when it is done.",
    );
  });

  it("says in one line why a sign-in without a code turned into the code way", () => {
    const google = "https://accounts.google.com/o/oauth2/auth?client_id=x";
    const why = "Antigravity could not open a browser here, so it gives a code instead.";
    const turned = signInWords(
      step({ provider: "antigravity", wants_code: true, ends_with_code: true, address: google, why_code: why }),
      "Antigravity",
    );
    expect(turned.why).toBe(why);
    expect(turned.lead).toBe("Open this page on any device and sign in to Antigravity. The page then shows a code: paste it below.");
    expect(turned.address).toEqual({ lead: "The page", url: google });
    expect(turned.wantsCode).toBe(true);
    // A version that cannot do it at all: the browser opened for the code way.
    const older = signInWords(
      step({
        provider: "antigravity",
        opened: true,
        wants_code: true,
        ends_with_code: true,
        address: google,
        why_code: "This version of Antigravity cannot sign in without a code, so it gives a code instead.",
      }),
      "Antigravity",
    );
    expect(older.why).toMatch(/^This version of Antigravity cannot sign in without a code/);
    expect(older.wantsCode).toBe(true);
    // Nothing to explain: an empty reason is no reason.
    expect(signInWords(step({ provider: "antigravity", wants_code: true, address: google, why_code: " " }), "Antigravity").why).toBeNull();
  });

  it("has something to say when it was over before there was anything to show", () => {
    expect(signInWords(step({}), "Claude Code")).toEqual({
      lead: "Finishing the sign-in to Claude Code…",
      address: null,
      code: null,
      wantsCode: false,
      why: null,
    });
    // A code is only asked for when there is a page that shows one.
    expect(signInWords(step({ wants_code: true }), "Claude Code").wantsCode).toBe(false);
  });
});

describe("the provider's own sign-in screen in the dialog", () => {
  it("is shown only where this computer's engine can do it", () => {
    expect(showsSignInScreen(["terminals", "sign_in", "sign_in_terminal"])).toBe(true);
    // An engine from before it: the window of its own, as before.
    expect(showsSignInScreen(["terminals", "sign_in"])).toBe(false);
    expect(showsSignInScreen(null)).toBe(false);
    expect(ownScreenLink("Claude Code")).toBe("Show Claude Code's own sign-in screen instead");
  });

  it("Settings → Accounts promises a small window only where one still opens", () => {
    expect(accountsFoot(["sign_in", "sign_in_terminal"])).toBe(
      `Signing in is done by the provider's own sign-in program, in your browser. Octet never sees your password. For the programs under "More programs" their own sign-in is shown inside the dialog.`,
    );
    expect(accountsFoot(["sign_in", "sign_in_terminal"])).not.toMatch(/window/);
    // An engine from before it: the window of its own still opens.
    expect(accountsFoot(["sign_in"])).toBe(
      `Signing in is done by the provider's own sign-in program, in your browser. Octet never sees your password. For the programs under "More programs" a small window opens for it.`,
    );
    expect(accountsFoot(null)).toMatch(/a small window opens for it\.$/);
  });

  it("says what to do while it runs, and how it ended", () => {
    const lead = "This is Cursor's own sign-in. Follow what it says below.";
    expect(signInScreenWords({ terminal: null, ended: null }, "Cursor", null)).toEqual({ lead, status: null, failed: false });
    expect(signInScreenWords({ terminal: "t1", ended: null }, "Cursor", null)).toEqual({ lead, status: null, failed: false });
    expect(signInScreenWords({ terminal: "t1", ended: { ok: true, code: 0 } }, "Cursor", null)).toEqual({
      lead,
      status: "Signed in.",
      failed: false,
    });
    const failed = signInScreenWords({ terminal: "t1", ended: { ok: false, code: 1 } }, "Cursor", null);
    expect(failed.failed).toBe(true);
    // No code number: the program may only have said "connected already".
    expect(failed.status).toBe("It ended without signing in. What it said is above.");
    expect(failed.status).not.toMatch(/code/);
    expect(signInScreenWords({ terminal: "t1", ended: { ok: false, code: 2 } }, "Cursor", null).status).toBe(
      "It ended without signing in. What it said is above.",
    );
    // Ended without a code (stopped from outside).
    expect(signInScreenWords({ terminal: "t1", ended: { ok: false, code: null } }, "Cursor", null).status).toBe(
      "Cursor's sign-in ended before it was finished. What it said last is above.",
    );
    // It could not even start: the engine's sentence.
    expect(signInScreenWords({ terminal: null, ended: null }, "Cursor", "Octet was restarted before the sign-in was finished.")).toEqual({
      lead,
      status: "Octet was restarted before the sign-in was finished.",
      failed: true,
    });
  });
});

describe("starting a sign-in anew from the dialog", () => {
  it("carries machine, account and again on, defaulting missing machine and account to null", () => {
    expect(sameSignIn({ machine: "m1", account: "acc-1", again: "a1" })).toEqual({
      machine: "m1",
      account: "acc-1",
      again: "a1",
    });
    expect(sameSignIn({ again: "a1" })).toEqual({
      machine: null,
      account: null,
      again: "a1",
    });
    expect(sameSignIn({ machine: undefined, account: undefined, again: null })).toEqual({
      machine: null,
      account: null,
      again: null,
    });
  });

  it("offers the program's own sign-in screen only when not signing an account in again", () => {
    expect(offersOwnSignIn({ again: "a1" })).toBe(false);
    expect(offersOwnSignIn({ again: null })).toBe(true);
  });
});
