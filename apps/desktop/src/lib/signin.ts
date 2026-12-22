// Signing in to a subscription inside the app: what the dialog says for each
// thing the provider's own sign-in program can ask of the person. Kept apart
// from the screen so it can be tested.
//
// The provider's program does the whole sign-in. Octet passes on the address
// it names and a code the person pastes; it keeps neither. At this computer
// Antigravity signs in without a code: its program opens the browser itself,
// and when it cannot, the dialog turns into the code way and says why.

import type { ProviderInfo, SignInStep } from "./types";

/** A sign-in that is under way in this window. */
export interface SignInFlow {
  provider: string;
  /** The program's name, for showing. */
  name: string;
  /** The person asked to sign in on another device. */
  device: boolean;
  /** What the engine said to show; `null` until it has answered. */
  step: SignInStep | null;
  /** What the provider's program said last: a code it did not take, say. */
  said: string | null;
  /** A code is with the provider's program, which has not answered yet. */
  sending: boolean;
  /** Why it did not work, once it is over. */
  problem: string | null;
  /**
   * The other computer that is being signed in (its id), and its name; `null`
   * for this computer. That computer's own copy of the program signs in;
   * the page only shows where to go and hands on a code.
   */
  machine?: string | null;
  where?: string | null;
  /** The id the subscription has on another computer, for it to have here too. */
  account?: string | null;
  /** The id of an existing account on that computer being signed in again; `null` for a new account. */
  again: string | null;
  /** It went through, but not as asked (signed in as somebody else): the sentence that says how. */
  note?: string | null;
  /**
   * The provider's own sign-in screen runs in a terminal inside the dialog
   * (`sign_in_terminal`), instead of a followed sign-in; left out or `null`
   * for a followed one.
   */
  screen?: SignInScreen | null;
}

/** The provider's own sign-in screen, in a terminal inside the dialog. */
export interface SignInScreen {
  /** The engine's terminal (its id); `null` until the engine has answered. */
  terminal: string | null;
  /** How its program ended; `null` while it runs. */
  ended: { ok: boolean; code: number | null } | null;
}

/**
 * Whether the provider's own sign-in screen can be shown inside the dialog:
 * the engine of this computer can do it. (Not on the phone, and not for
 * another computer: there is nobody at it, and its terminal stays there.)
 */
export function showsSignInScreen(capabilities: readonly string[] | null): boolean {
  return capabilities !== null && capabilities.includes("sign_in_terminal");
}

/**
 * The last line of Settings → Accounts at the computer. Where the engine can
 * show a program's own sign-in inside the dialog, no window opens; an engine
 * from before that still opens one for the programs under "More programs".
 */
export function accountsFoot(capabilities: readonly string[] | null): string {
  const lead = "Signing in is done by the provider's own sign-in program, in your browser. Octet never sees your password.";
  return showsSignInScreen(capabilities)
    ? `${lead} For the programs under "More programs" their own sign-in is shown inside the dialog.`
    : `${lead} For the programs under "More programs" a small window opens for it.`;
}

/** What the dialog says while the provider's own sign-in screen is in it. */
export interface SignInScreenWords {
  lead: string;
  /** How it ended, once it has; `null` while it runs. */
  status: string | null;
  /** It ended without signing in (or could not start): "Try again" is offered. */
  failed: boolean;
}

export function signInScreenWords(screen: SignInScreen, name: string, problem: string | null): SignInScreenWords {
  const lead = `This is ${name}'s own sign-in. Follow what it says below.`;
  if (problem !== null) return { lead, status: problem, failed: true };
  if (screen.ended === null) return { lead, status: null, failed: false };
  if (screen.ended.ok) return { lead, status: "Signed in.", failed: false };
  // No exit code in the sentence: a program often ends this way after saying
  // something ordinary ("… is connected already"), which is in the terminal.
  return {
    lead,
    status:
      screen.ended.code === null
        ? `${name}'s sign-in ended before it was finished. What it said last is above.`
        : "It ended without signing in. What it said is above.",
    failed: true,
  };
}

/** The link that shows the provider's own sign-in screen instead of a followed sign-in. */
export function ownScreenLink(name: string): string {
  return `Show ${name}'s own sign-in screen instead`;
}

/** What a sign-in started anew from the dialog carries on: the same computer, the same subscription of another computer, the same account to sign in again. */
export function sameSignIn(flow: Pick<SignInFlow, "machine" | "account" | "again">): {
  machine: string | null;
  account: string | null;
  again: string | null;
} {
  return {
    machine: flow.machine ?? null,
    account: flow.account ?? null,
    again: flow.again,
  };
}

/** Whether the dialog offers the program's own sign-in screen (or a terminal window) instead: never while an account is signed in again, since both add an account. */
export function offersOwnSignIn(flow: Pick<SignInFlow, "again">): boolean {
  return flow.again === null;
}

/**
 * Whether this program's sign-in is done in the app. Only where the program
 * says so (it was tried with the real one) and the engine that is running
 * can do it; else the provider's program talks in a window of its own.
 */
export function signsInHere(
  provider: Pick<ProviderInfo, "guided_sign_in">,
  capabilities: readonly string[] | null,
): boolean {
  return provider.guided_sign_in === true && capabilities !== null && capabilities.includes("sign_in");
}

/** What the dialog says for a step. */
export interface SignInWords {
  /** What to do. */
  lead: string;
  /** An address to show, with the sentence that goes before it. */
  address: { lead: string; url: string } | null;
  /** A code to type in on the page. */
  code: string | null;
  /** The page shows a code that is pasted into the dialog. */
  wantsCode: boolean;
  /**
   * Why there is a code after all: the sign-in was to go without one and the
   * program could not do that here. `null` when there is nothing to explain.
   */
  why: string | null;
}

const OPENED = "Your browser has opened. Approve the sign-in there; this closes by itself when it is done.";

export function signInWords(step: SignInStep, name: string): SignInWords {
  const why = (step.why_code ?? "").trim();
  return { ...wordsOf(step, name), why: why === "" ? null : why };
}

function wordsOf(step: SignInStep, name: string): Omit<SignInWords, "why"> {
  const address = step.address ?? null;
  const local = step.local_address ?? null;
  const code = step.show_code ?? null;
  const wantsCode = step.wants_code === true && address !== null;
  // A page to open, and a code to type in there.
  if (address !== null && code !== null) {
    return {
      lead: `Open this page on any device and sign in to ${name}. Then enter the code below on that page.`,
      address: { lead: "The page", url: address },
      code,
      wantsCode: false,
    };
  }
  if (step.opened === true) {
    // The page ends by showing a code (Antigravity's Google page): nothing closes by itself.
    if (wantsCode && address !== null && step.ends_with_code === true) {
      return {
        lead: `Your browser has opened. Sign in to ${name} there; the page then shows a code: paste it below.`,
        address: { lead: "Signing in on another device? Open this page there instead.", url: address },
        code: null,
        wantsCode: true,
      };
    }
    if (wantsCode && address !== null) {
      return {
        lead: OPENED,
        address: {
          lead: "No browser, or signing in on another device? Open this page instead. It shows a code when you have approved: paste the code below.",
          url: address,
        },
        code: null,
        wantsCode: true,
      };
    }
    return {
      // Antigravity without a code: its program opened the browser and waits; nothing to paste.
      lead:
        step.provider === "antigravity"
          ? `Your browser has opened. Sign in to ${name} there; this closes by itself when it is done.`
          : OPENED,
      address: local === null ? null : { lead: "If no browser opened, open this page on this computer.", url: local },
      code: null,
      wantsCode: false,
    };
  }
  if (address !== null) {
    return {
      lead: wantsCode
        ? step.ends_with_code === true
          ? `Open this page on any device and sign in to ${name}. The page then shows a code: paste it below.`
          : `Open this page on any device and approve the sign-in to ${name}. It then shows a code: paste the code below.`
        : `Open this page on any device and approve the sign-in to ${name}.`,
      address: { lead: "The page", url: address },
      code: null,
      wantsCode,
    };
  }
  // It was over before there was anything to show.
  return { lead: `Finishing the sign-in to ${name}…`, address: null, code: null, wantsCode: false };
}
