// Carrying on by itself, through the store against the stand-in: the card at
// the end of a waiting thread, Continue now (Octet's own message, then an
// answer), a refusal that stays in the card, Cancel, a message that ends the
// wait, the mark in the list (never counted among the threads to look at),
// the failed turns of the new kinds, a device that may only look, an engine
// from before, the two settings, and the phone (its card, and a tap on its
// notification). The screens are drawn into text (no browser here).

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { BY_OCTET, LONGEST_TITLE, rowWords, WAIT_TITLE } from "./carryon";
import { kindOf, openWithOthers, tick, until, type Page } from "./others.fixture";
import { openPhone, phoneSwitches, type PhonePage } from "./phone.fixture";
import type { Request, ThreadSnapshot } from "./types";

vi.setConfig({ testTimeout: 20_000 });

// A fixed clock: the card says "In 11 minutes, at 12:11", and near midnight the
// real clock made that "tomorrow 00:05" (seen once). Only the date is faked, and
// it still moves on with real time, so the stand-in's timers and waits run as
// they do everywhere else; noon leaves every wait of these tests on the same day.
beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"], shouldAdvanceTime: true });
  vi.setSystemTime(new Date(2026, 10, 30, 12, 0, 0));
});
afterEach(() => {
  vi.useRealTimers();
});

interface CarrySwitches {
  waitLimit(thread?: string): string;
  waitBusy(thread?: string): string;
  waitOffline(thread?: string): string;
  waitSignedOut(thread?: string): string;
  waitAgain(thread?: string): string;
  refuseContinue(refuses: boolean): string;
  carryOn(on: boolean): string;
  rights(to: "everything" | "look"): string;
}
const pretend = () => (globalThis as unknown as { octetMock: CarrySwitches }).octetMock;

/** The page as HTML (a first paint), and what a person reads of it: its text, and what hovering and a screen reader say. */
async function draw(element?: () => Promise<unknown>): Promise<{ html: string; text: string }> {
  vi.stubGlobal("self", globalThis);
  const React = await import("react");
  const { renderToString } = await import("react-dom/server");
  const made = element ? await element() : React.createElement((await import("../App")).App);
  const html = renderToString(made as Parameters<typeof renderToString>[0]);
  const said = [...html.matchAll(/\b(?:title|aria-label|placeholder|alt|value)="([^"]*)"/g)].map((match) => match[1]);
  const text = [html.replace(/<!-- -->/g, "").replace(/<[^>]+>/g, " "), ...said]
    .join(" ")
    .replace(/&#x27;/g, "'")
    .replace(/&quot;/g, '"')
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/\s+/g, " ");
  return { html, text };
}

/** The buttons and auto-continue checkbox of the card, as drawn. */
function cardButtons(html: string): { continueNow: "missing" | "on" | "off"; cancel: "missing" | "on" | "off" } {
  const card = html.match(/<section class="wait-card"[\s\S]*?<\/section>/)?.[0] ?? "";
  const button = (label: string) => {
    const found = [...card.matchAll(/<button[^>]*>([\s\S]*?)<\/button>/g)].find((match) => match[1]!.replace(/<[^>]+>/g, "").trim() === label);
    if (found === undefined) return "missing" as const;
    return /\sdisabled(=""|\s|>)/.test(found[0]) ? ("off" as const) : ("on" as const);
  };
  return { continueNow: button("Continue now"), cancel: button("Cancel") };
}

function autoCheckbox(html: string): "missing" | "checked" | "unchecked" | "disabled" {
  const card = html.match(/<section class="wait-card"[\s\S]*?<\/section>/)?.[0] ?? "";
  const input = card.match(/<label class="wait-card-auto"[\s\S]*?<input[^>]*>/)?.[0];
  if (input === undefined) return "missing";
  if (/\sdisabled(=""|\s|>)/.test(input)) return "disabled";
  return /\schecked(=""|\s|>)/.test(input) ? "checked" : "unchecked";
}

const waitingOf = (page: Page | PhonePage, thread: string) => page.store.waitingShown(page.store.getState(), thread);

/** Put a thread into a wait, and open it once its history is there. */
async function waitsAndOpen(page: Page | PhonePage, thread: string, how: (thread: string) => string): Promise<void> {
  how(thread);
  await until(() => waitingOf(page, thread) !== null, "the wait never arrived");
  page.store.selectThread(thread, true);
  await until(() => page.store.getState().loaded[thread] === true, `${thread} was never loaded`);
  await tick(30);
}

/** How many threads the list says are to look at. */
const lookAt = (text: string) => Number(text.match(/(\d+) to look at/)?.[1] ?? 0);

const asked = (page: Page | PhonePage, kind: string) => page.asked.filter(({ req }) => kindOf(req) === kind);

describe("a thread that waits to carry on, on this computer", () => {
  it("shows the card at the end of the conversation, and a quiet mark in the list that is not one to look at", async () => {
    const page = await openWithOthers();
    const { store } = page;
    const before = await draw();
    const count = lookAt(before.text);
    expect(before.text).not.toContain("waiting until");

    // Nobody has it open: it is marked as a failed turn is, but the list does not count it.
    pretend().waitLimit("t4");
    await until(() => waitingOf(page, "t4") !== null, "the wait never arrived");
    const waiting = waitingOf(page, "t4")!;
    expect(waiting).toMatchObject({ reason: "limit", attempt: 1 });
    expect(store.getState().threads.t4!.meta.unread).toBe(true);
    expect(store.getState().threads.t4!.meta.status).toBe("error");
    const listed = await draw();
    expect(listed.text).toContain(rowWords(waiting));
    expect(lookAt(listed.text)).toBe(count);
    expect(listed.text).toContain(`Why are invoices sent twice? — ${rowWords(waiting)}`);
    expect(listed.text).not.toContain("Why are invoices sent twice? — error");
    // The row's mark is the quiet one, not the red dot of a failure.
    const row = listed.html.match(/<button type="button" class="thread-row[^"]*"[^>]*title="Why are invoices sent twice\?[\s\S]*?<\/button>/)?.[0] ?? "";
    expect(row).toContain("thread-waiting-mark");
    expect(row).not.toContain("dot-error");

    store.selectThread("t4", true);
    await until(() => store.getState().loaded.t4 === true, "t4 was never loaded");
    await tick(30);
    const shown = await draw();
    expect(shown.text).toContain("Waiting for the limit to reset");
    expect(shown.text).toContain(waiting.message);
    expect(shown.text).toMatch(/In 1[12] minutes, at \d\d:\d\d/);
    expect(shown.text).not.toContain("Try 1 of 4");
    expect(cardButtons(shown.html)).toEqual({ continueNow: "on", cancel: "on" });
    expect(autoCheckbox(shown.html)).toBe("checked");
    expect(shown.text).toContain("Continue automatically");
    // Nothing says it failed (the header carries no state words since stage 9: the card says it waits);
    // the limit's own line keeps its link.
    expect(shown.html).not.toContain("status-error");
    expect(shown.text).toContain("See your accounts and their usage");
  });

  it("carries on with Continue now: Octet's own message, drawn as Octet's, then an answer; the card goes", async () => {
    const page = await openWithOthers();
    const { store } = page;
    await waitsAndOpen(page, "t4", pretend().waitLimit);
    const going = store.continueNow("t4");
    // While it is on its way, both buttons wait.
    await tick(0);
    expect(store.waitAskOf(store.getState(), "t4")?.busy).toBe(true);
    expect(cardButtons((await draw()).html)).toEqual({ continueNow: "off", cancel: "off" });
    expect(await going).toBeNull();
    expect(asked(page, "continue_now").map(({ req }) => req)).toEqual([{ continue_now: { thread: "t4" } }] satisfies Request[]);

    await until(() => waitingOf(page, "t4") === null, "the wait never ended");
    expect(store.waitAskOf(store.getState(), "t4")).toBeNull();
    await until(() => page.said("t4").at(-1)?.startsWith("assistant: Here is a **sample answer**") === true, "no answer came");
    const items = store.getState().transcripts.t4!.items;
    const octets = items.filter((item) => item.type === "user" && item.byOctet === true);
    expect(octets.map((item) => item.type === "user" && item.text)).toEqual(["Carry on from where you stopped."]);
    expect(store.getState().threads.t4!.meta.carried_on).toBe(1);

    const shown = await draw();
    expect(shown.text).toContain(`${BY_OCTET} Carry on from where you stopped.`);
    // Not the person's bubble, and nothing to go back to or fork from on it.
    expect(shown.html).toMatch(/<div class="item item-octet"[ >]/);
    expect(shown.html).not.toMatch(/<div class="bubble">[^<]*Carry on from where you stopped\./);
    expect(shown.html).not.toContain('class="wait-card"');
  });

  it("toggles Continue automatically on the wait card and preserves unsent draft when carrying on", async () => {
    const page = await openWithOthers();
    const { store } = page;
    const { setUnsent, unsent } = await import("./unsent");
    await waitsAndOpen(page, "t4", pretend().waitLimit);

    // Checked by default.
    const initial = await draw();
    expect(autoCheckbox(initial.html)).toBe("checked");

    // Unchecking sends set_wait_auto_continue(false), keeps the wait card, and updates copy.
    expect(await store.setWaitAutoContinue("t4", false)).toBeNull();
    expect(asked(page, "set_wait_auto_continue").map(({ req }) => req)).toEqual([
      { set_wait_auto_continue: { thread: "t4", auto_continue: false } },
    ] satisfies Request[]);
    await until(() => waitingOf(page, "t4")?.auto_continue === false, "auto_continue never flipped false");
    const unchecked = await draw();
    expect(autoCheckbox(unchecked.html)).toBe("unchecked");
    expect(unchecked.text).toContain("Octet will not continue automatically.");

    // Typing a draft while waiting stays intact when carrying on automatically / via Continue now.
    const typed = "Please also update the README after fixing the test.";
    setUnsent("t4", typed);
    expect(await store.setWaitAutoContinue("t4", true)).toBeNull();
    await until(() => waitingOf(page, "t4")?.auto_continue === true, "auto_continue never flipped true");
    expect(autoCheckbox((await draw()).html)).toBe("checked");
    expect(await store.continueNow("t4")).toBeNull();
    await until(() => waitingOf(page, "t4") === null, "the wait never ended");
    expect(unsent.get("t4")).toBe(typed);
  });

  it("keeps the engine's refusal in the card, quietly, and the card stays", async () => {
    const page = await openWithOthers();
    const { store } = page;
    pretend().refuseContinue(true);
    await waitsAndOpen(page, "t4", pretend().waitLimit);
    const refused = await store.continueNow("t4");
    expect(refused).toMatch(/^Octet cannot carry on yet: the account “Personal” is still out of usage until \d\d:\d\d\.$/);
    expect(store.waitAskOf(store.getState(), "t4")).toMatchObject({ busy: false, problem: refused });
    expect(waitingOf(page, "t4")).not.toBeNull();
    const shown = await draw();
    expect(shown.text).toContain(refused!);
    expect(shown.html).toContain('class="wait-card-problem"');
    expect(cardButtons(shown.html)).toEqual({ continueNow: "on", cancel: "on" });
    // (Not as a message that comes and goes.)
    expect(store.getState().toasts.map((toast) => toast.text)).not.toContain(refused);

    // A later wait does not carry the old refusal.
    pretend().refuseContinue(false);
    pretend().waitBusy("t4");
    await until(() => waitingOf(page, "t4")?.reason === "overloaded", "the next wait never arrived");
    expect(store.waitAskOf(store.getState(), "t4")).toBeNull();
    expect((await draw()).text).not.toContain(refused!);
  });

  it("ends the wait with Cancel, and with a message the person sends", async () => {
    const page = await openWithOthers();
    const { store } = page;
    await waitsAndOpen(page, "t4", pretend().waitOffline);
    expect(await store.cancelWait("t4")).toBeNull();
    expect(asked(page, "cancel_wait").map(({ req }) => req)).toEqual([{ cancel_wait: { thread: "t4" } }] satisfies Request[]);
    await until(() => waitingOf(page, "t4") === null, "the wait never ended");
    await until(
      () => store.getState().transcripts.t4!.items.some((item) => item.type === "info" && item.text === "Octet will not carry on by itself: the wait was cancelled."),
      "the line never came",
    );
    expect((await draw()).html).not.toContain('class="wait-card"');
    // Asked again, the engine says there is nothing to cancel: said in no card, since there is none.
    expect(await store.cancelWait("t4")).toBeNull();
    expect(asked(page, "cancel_wait")).toHaveLength(1);

    // Waiting again: sending a message is allowed as always, and the engine ends the wait.
    pretend().waitLimit("t4");
    await until(() => waitingOf(page, "t4") !== null, "the second wait never arrived");
    expect(await store.send("Never mind, let us look at the docs instead.")).toBe(true);
    await until(() => waitingOf(page, "t4") === null, "the message did not end the wait");
    expect(store.getState().threads.t4!.meta.carried_on).toBe(0);
    expect(asked(page, "continue_now")).toHaveLength(0);
  });

  it("says a busy service and a lost connection as that, and counts the tries from the second", async () => {
    const page = await openWithOthers();
    await waitsAndOpen(page, "t4", pretend().waitBusy);
    const busy = await draw();
    expect(busy.text).toContain("Waiting for the service");
    expect(busy.text).toContain("Claude Code is busy. Octet will try again in 30 seconds.");
    expect(busy.text).toMatch(/In (30|29|28) seconds, at \d\d:\d\d/);
    expect(busy.text).toContain("The service is busy API Error: 529 Overloaded");
    expect(busy.text).not.toContain("See your accounts and their usage");
    expect(busy.text).not.toContain("Try ");

    pretend().waitAgain("t4");
    await until(() => waitingOf(page, "t4")?.attempt === 2, "the second try never came");
    const again = await draw();
    expect(again.text).toContain("Try 2 of 4");
    expect(again.text).toContain("Claude Code is busy. Octet will try again in 1 minute.");

    pretend().waitOffline("t4");
    await until(() => waitingOf(page, "t4")?.reason === "offline", "the offline wait never came");
    const offline = await draw();
    expect(offline.text).toContain("Waiting for the connection");
    expect(offline.text).toContain("The service could not be reached Unable to connect to API (ECONNREFUSED)");
    expect(offline.text).toContain(`Why are invoices sent twice? — waiting for the connection`);
  });

  it("marks Octet's own message in the queue as Octet's", async () => {
    const page = await openWithOthers();
    const { store } = page;
    store.selectThread("t3", true);
    await until(() => store.getState().loaded.t3 === true, "t3 was never loaded");
    const running = store.getState().threads.t3!;
    const queued: ThreadSnapshot = {
      ...running,
      queue: [{ id: 7, text: "Carry on from where you stopped.", by_octet: true }, ...running.queue],
    };
    const React = await import("react");
    const { Composer } = await import("../components/Composer");
    const { text, html } = await draw(async () => React.createElement(Composer, { thread: queued }));
    expect(text).toContain(`queued ${BY_OCTET} Carry on from where you stopped.`);
    expect(text).toContain("queued Also make sure the buttons keep enough contrast");
    expect(html.match(/class="queued queued-octet"/g)).toHaveLength(1);
  });

  it("shows nothing of it with an engine from before", async () => {
    const page = await openWithOthers();
    const { store } = page;
    const count = lookAt((await draw()).text);
    pretend().waitLimit("t4");
    await until(() => waitingOf(page, "t4") !== null, "the wait never arrived");
    expect(lookAt((await draw()).text)).toBe(count);
    pretend().carryOn(false);
    await until(() => store.getState().capabilities?.includes("carry_on") === false, "the engine was never replaced");
    await until(() => store.getState().phase === "ready", "the page never was ready again");
    // The thread's meta still says it, but its engine does not list the capability.
    expect(store.getState().threads.t4!.meta.waiting).toBeTruthy();
    expect(waitingOf(page, "t4")).toBeNull();
    const listed = await draw();
    expect(listed.text).not.toContain("waiting until");
    expect(listed.html).not.toContain("thread-waiting-mark");
    // (A failed turn not looked at yet, counted among the threads to look at, as before.)
    expect(lookAt(listed.text)).toBe(count + 1);
    store.selectThread("t4", true);
    await until(() => store.getState().loaded.t4 === true, "t4 was never loaded");
    const shown = await draw();
    expect(shown.html).not.toContain('class="wait-card"');
    expect(await store.continueNow("t4")).toBeNull();
    expect(asked(page, "continue_now")).toHaveLength(0);
    store.openSettings("general");
    const settings = await draw();
    expect(settings.text).not.toContain(WAIT_TITLE);
    expect(settings.text).not.toContain(LONGEST_TITLE);
    expect(pretend().waitLimit("t6")).toBe("This engine is from before carrying on by itself: octetMock.carryOn(true) first.");
  });

  it("has its two settings beside the failover switch, and they go to the engine and back", async () => {
    const page = await openWithOthers();
    const { store } = page;
    store.openSettings("general");
    const first = await draw();
    expect(first.text).toContain(`${WAIT_TITLE} When a thread stops because a limit was reached`);
    expect(first.text).toContain(`${LONGEST_TITLE} A limit that resets later than this is not waited for`);
    expect(first.text.indexOf("Carry on with the next account")).toBeLessThan(first.text.indexOf(WAIT_TITLE));
    expect(first.html).toMatch(/<option value="one_day" selected="">24 hours<\/option>/);
    expect(first.html).toMatch(new RegExp(`role="switch" aria-checked="true" aria-label="${WAIT_TITLE}"`));
    expect(first.html).not.toMatch(/<select[^>]*aria-label="Longest wait"[^>]*disabled/);

    store.changeSettings({ longest_wait: "six_hours" });
    store.changeSettings({ wait_for_reset: false });
    await until(() => asked(page, "set_settings").length === 2, "the settings never went");
    const sent = asked(page, "set_settings").map(({ req }) => (req as Extract<Request, { set_settings: unknown }>).set_settings.settings);
    expect(sent[0]).toMatchObject({ longest_wait: "six_hours", wait_for_reset: true });
    expect(sent[1]).toMatchObject({ longest_wait: "six_hours", wait_for_reset: false });
    // As the engine has them now.
    const back = await page.api.request("settings");
    expect(back).toMatchObject({ settings: { wait_for_reset: false, longest_wait: "six_hours" } });
    const second = await draw();
    expect(second.html).toMatch(new RegExp(`role="switch" aria-checked="false" aria-label="${WAIT_TITLE}"`));
    expect(second.html).toMatch(/<select[^>]*aria-label="Longest wait"[^>]*disabled=""/);
    expect(second.html).toMatch(/<option value="six_hours" selected="">6 hours<\/option>/);
  });
});

describe("a thread that waits to carry on, on the phone", () => {
  it("shows the card and the mark for a thread of PC, and opens it from a tap on its notification", async () => {
    const page = await openPhone();
    const { store, mock } = page;
    pretend().waitLimit("t4");
    await until(() => waitingOf(page, "t4") !== null, "the wait never reached the phone");
    expect(store.getState().home.t4).toBe(mock.MOCK_THIS_PC);
    const waiting = waitingOf(page, "t4")!;
    expect((await draw()).text).toContain(rowWords(waiting));

    // The notification "Waiting until …" is tapped: the thread opens as for any other.
    phoneSwitches().tapped("pc", "t4");
    store.probeConnect();
    await until(() => store.getState().selected === "t4", "t4 was never opened");
    expect(store.getState().threadOpen).toBe(true);
    await until(() => store.getState().loaded.t4 === true, "t4 was never loaded");
    const shown = await draw();
    expect(shown.text).toContain(waiting.message);
    expect(cardButtons(shown.html)).toEqual({ continueNow: "on", cancel: "on" });
    expect(await store.continueNow("t4")).toBeNull();
    await until(() => waitingOf(page, "t4") === null, "the wait never ended");
    expect(page.sent.filter(({ req }) => kindOf(req) === "continue_now").map(({ machine }) => machine)).toEqual([mock.MOCK_THIS_PC]);
  });

  it("shows a device that may only look the card without its buttons", async () => {
    const page = await openPhone();
    const { store } = page;
    pretend().rights("look");
    await until(() => store.getState().connect?.rights === "look", "the rights never changed");
    await waitsAndOpen(page, "t4", pretend().waitLimit);
    const shown = await draw();
    expect(shown.text).toContain("Waiting for the limit to reset");
    expect(shown.text).toContain(waitingOf(page, "t4")!.message);
    expect(cardButtons(shown.html)).toEqual({ continueNow: "missing", cancel: "missing" });
    expect(autoCheckbox(shown.html)).toBe("missing");
  });

  it("shows the Sign in again card when signed out, queues messages meanwhile, and resumes after sign-in", async () => {
    const page = await openWithOthers();
    const { store } = page;
    await waitsAndOpen(page, "t4", pretend().waitSignedOut);

    // The card shows Sign in again and Cancel, never Continue now / Send now.
    const shown = await draw();
    expect(shown.text).toContain("Signed out");
    expect(shown.text).toContain("Messages you send meanwhile will wait and go through once you sign in.");
    expect(shown.text).toContain("Sign in again");
    expect(cardButtons(shown.html)).toEqual({ continueNow: "missing", cancel: "on" });

    // Sending a message while signed out holds it in the queue and keeps the signed_out wait.
    await store.send("carry on after auth");
    await until(() => {
      const snap = store.getState().threads.t4;
      return snap?.queue_held === true && snap.queue.some((m) => m.text === "carry on after auth");
    }, "queued message never appeared while signed out");
    expect(waitingOf(page, "t4")?.reason).toBe("signed_out");

    // Signing the thread's account in again clears the wait and runs the queued message.
    const threadSnap = store.getState().threads.t4!;
    const accountId =
      threadSnap.meta.account ??
      store.getState().accounts.find((a) => a.provider === threadSnap.meta.target.provider && a.kind === "subscription")?.id;
    expect(accountId).toBeTruthy();
    await store.signIn(threadSnap.meta.target.provider, false, { again: accountId! });
    await until(() => store.getState().signIn?.step !== null, "sign-in step never arrived");
    await store.sendSignInCode("good");

    await until(() => {
      const snap = store.getState().threads.t4;
      return snap?.meta.waiting == null && snap?.queue.length === 0;
    }, "thread did not clear wait and drain queue after signing in again");
  });
});
