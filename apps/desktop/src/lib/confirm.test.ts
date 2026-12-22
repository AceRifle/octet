// Octet's own yes/no question: the queue (one at a time, a second waits), the
// answers its controls give (yes, Cancel, Escape and a press outside), where
// the keyboard starts and that it goes back, the dialog as drawn, and that
// every question the app asks has a title and a word on its yes button.

import { describe, expect, it, vi } from "vitest";

import { answersOf, CANCEL, firstFocus, NO, Questions, type Answer, type Asked, type Question } from "./confirm";
import { deleteQuestion as libraryDelete, restoreQuestion } from "./libraryedit";
import { createQuestion, removeGithubQuestion } from "./github";
import { removeQuestion } from "./projectpages";
import { relocateQuestion } from "./projectrelocate";
import { mergeAllQuestion, undoQuestion } from "./projectwork";
import { removePassphraseQuestion, removeSecretQuestion } from "./secrets";
import { forgetIdentityQuestion, removeServerQuestion } from "./servers";

const DELETE: Question = { title: 'Delete thread "Plan"?', body: "This permanently clears conversation history for this thread.", yes: "Delete", destroys: true };
const RESTORE: Question = { title: "Go back to Octet's own skill \"plan\"?", body: "Your changes to it are lost.", yes: "Go back", destroys: true };
const PLAIN: Question = { title: "Send it now?", yes: "Send" };

function queue() {
  const shown: (Asked | null)[] = [];
  const focus = { save: vi.fn(), restore: vi.fn() };
  const questions = new Questions((asked) => shown.push(asked), focus);
  return { questions, shown, focus };
}

describe("a question", () => {
  it("is answered yes by its yes button, and the box that was ticked goes with it", async () => {
    const { questions } = queue();
    const asked = questions.ask({ ...DELETE, check: { label: "Delete the worktree too" } });
    let ticked = true;
    answersOf(asked.id, (id, answer) => questions.answer(id, answer), () => ticked).yes();
    expect(await asked.answer).toEqual({ yes: true, checked: true });
    ticked = false;
    const again = questions.ask({ ...DELETE, check: { label: "Delete the worktree too" } });
    answersOf(again.id, (id, answer) => questions.answer(id, answer), () => ticked).yes();
    expect(await again.answer).toEqual({ yes: true, checked: false });
  });

  it("is answered no by Cancel, and by Escape and a press outside (the dialog's close)", async () => {
    for (const control of ["cancel", "close"] as const) {
      const { questions } = queue();
      const asked = questions.ask({ ...DELETE, check: { label: "Delete the worktree too" } });
      answersOf(asked.id, (id, answer) => questions.answer(id, answer), () => true)[control]();
      // No, and a ticked box means nothing then.
      expect(await asked.answer).toEqual(NO);
      expect(questions.shown).toBeNull();
    }
  });

  it("says no box was ticked when none was shown", async () => {
    const { questions } = queue();
    const asked = questions.ask(DELETE);
    questions.answer(asked.id, { yes: true, checked: true });
    expect(await asked.answer).toEqual({ yes: true, checked: false });
  });

  it("starts the keyboard on Cancel when it destroys something, else on the yes button", () => {
    expect(firstFocus(DELETE)).toBe("cancel");
    expect(firstFocus(RESTORE)).toBe("cancel");
    expect(firstFocus(PLAIN)).toBe("yes");
    expect(firstFocus({ ...PLAIN, destroys: false })).toBe("yes");
  });

  it("notes where the keyboard was when it comes up, and sends it back there after the last answer", () => {
    const { questions, focus } = queue();
    const first = questions.ask(DELETE);
    expect(focus.save).toHaveBeenCalledTimes(1);
    const second = questions.ask(PLAIN);
    // Not again for a question that waits: the keyboard goes back where it was before the first.
    expect(focus.save).toHaveBeenCalledTimes(1);
    questions.answer(first.id, NO);
    expect(focus.restore).not.toHaveBeenCalled();
    questions.answer(second.id, NO);
    expect(focus.restore).toHaveBeenCalledTimes(1);
  });

  it("waits behind the one on screen, and comes up when that one is answered", async () => {
    const { questions, shown } = queue();
    const first = questions.ask(DELETE);
    const second = questions.ask(PLAIN);
    expect(questions.shown?.title).toBe(DELETE.title);
    expect(questions.behind).toBe(1);
    expect(shown.map((asked) => asked?.title ?? null)).toEqual([DELETE.title]);
    // The first is answered: the second comes up.
    questions.answer(first.id, { yes: true, checked: false });
    expect(await first.answer).toEqual({ yes: true, checked: false });
    expect(questions.shown?.title).toBe(PLAIN.title);
    questions.answer(second.id, NO);
    expect(await second.answer).toEqual(NO);
    expect(shown.map((asked) => asked?.title ?? null)).toEqual([DELETE.title, PLAIN.title, null]);
  });

  it("is filled in where it stands, also while it waits", () => {
    const { questions, shown } = queue();
    const first = questions.ask(DELETE);
    const second = questions.ask(PLAIN);
    questions.update(first.id, { detail: "The 3 files in its own folder are deleted too." });
    expect(shown.at(-1)).toMatchObject({ id: first.id, detail: "The 3 files in its own folder are deleted too." });
    const count = shown.length;
    questions.update(second.id, { body: "It goes to the AI at once." });
    // (Not shown yet: the screen is not told.)
    expect(shown).toHaveLength(count);
    questions.answer(first.id, NO);
    expect(shown.at(-1)).toMatchObject({ id: second.id, body: "It goes to the AI at once." });
    // A question that was answered is not filled in any more.
    questions.update(first.id, { detail: "late" });
    expect(shown.at(-1)?.id).toBe(second.id);
  });
});

describe("the dialog, as drawn", () => {
  async function draw(asked: Asked): Promise<string> {
    vi.stubGlobal("location", { search: "" });
    vi.stubGlobal("window", {});
    vi.stubGlobal("document", { hidden: true });
    vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => undefined, removeItem: () => undefined });
    vi.stubGlobal("self", globalThis);
    vi.stubGlobal("HTMLElement", class {});
    const React = await import("react");
    const { renderToString } = await import("react-dom/server");
    const { ConfirmQuestion } = await import("../components/ConfirmDialog");
    return renderToString(React.createElement(ConfirmQuestion, { asked, answer: () => undefined }));
  }

  it("is T3 Code's alert dialog: the question as the title, what is lost under it, Cancel then Delete in red", async () => {
    const html = await draw({ ...DELETE, id: 1 });
    expect(html).toMatch(/role="alertdialog"/);
    expect(html).toMatch(/<h2>Delete thread &quot;Plan&quot;\?<\/h2>/);
    expect(html).toContain("This permanently clears conversation history for this thread.");
    const cancel = html.indexOf(`>${CANCEL}</button>`);
    const yes = html.indexOf(">Delete</button>");
    expect(cancel).toBeGreaterThan(-1);
    expect(yes).toBeGreaterThan(cancel);
    expect(html).toMatch(/class="button button-destructive"[^>]*>Delete<\/button>/);
    expect(html).not.toMatch(/Are you sure/i);
    expect(html).not.toContain('type="checkbox"');
  });

  it("shows the engine's detail and an unticked box once they are known", async () => {
    const html = await draw({
      ...DELETE,
      id: 2,
      detail: "The 3 files in its own folder are deleted too.",
      check: { label: "Delete the worktree too", note: "Changes in it that were not committed are lost." },
    });
    expect(html).toContain("The 3 files in its own folder are deleted too.");
    expect(html).toMatch(/<input type="checkbox"\/>/);
    expect(html).toContain("Delete the worktree too");
    expect(html).toContain("Changes in it that were not committed are lost.");
  });

  it("draws the yes button of a question that destroys nothing in the main colour", async () => {
    const html = await draw({ ...PLAIN, id: 3 });
    expect(html).toMatch(/class="button button-primary"[^>]*>Send<\/button>/);
  });
});

describe("every question the app asks", () => {
  /** Every source file of the page, but the tests. */
  const sources = import.meta.glob<string>(["../**/*.ts", "../**/*.tsx", "!../**/*.test.ts"], {
    query: "?raw",
    import: "default",
    eager: true,
  });

  it("is asked in Octet's own dialog, with a title and a word on its yes button, and never 'Are you sure'", async () => {
    expect(Object.keys(sources).length).toBeGreaterThan(50);
    const askers = new Map<string, string[]>();
    for (const [file, text] of Object.entries(sources)) {
      // Nothing asks the operating system or the browser any more.
      expect(text, file).not.toMatch(/window\.confirm|\bapi\.confirm\(|pageConfirm/);
      // Every question asked, by what makes it.
      for (const call of text.matchAll(/\b(?:confirmAsk|askQuestion|asking\.ask)\((\w+)\(/g)) {
        // (Keys are as seen from this folder: ./store.ts, ../components/….)
        const where = file.replace(/^\.\//, "lib/").replace(/^\.\.\//, "");
        askers.set(where, [...(askers.get(where) ?? []), call[1]!]);
      }
      // And nothing asks with words of its own made up on the spot.
      expect(text, file).not.toMatch(/\b(?:confirmAsk|askQuestion|asking\.ask)\(\s*["'`{]/);
    }
    expect(Object.fromEntries(askers)).toEqual({
      "lib/store.ts": [
        "relocateQuestion",
        "deleteQuestion",
        "restoreQuestion",
        "removeQuestion",
        "undoQuestion",
        "undoQuestion",
        "mergeAllQuestion",
        "removeGithubQuestion",
        "forgetIdentityQuestion",
        "removeServerQuestion",
        "removePassphraseQuestion",
        "removeSecretQuestion",
        "createQuestion",
      ],
      "lib/threadactions.ts": ["deleteQuestion"],
    });

    // And each of those questions, for every kind of thing it is asked about.
    const { deleteQuestion: threadDelete } = await import("./threadactions");
    const asked: Question[] = [
      threadDelete("Plan the release"),
      ...(["agent", "skill", "command"] as const).flatMap((kind) => [
        libraryDelete(kind, "x", true),
        libraryDelete(kind, "x", false),
        restoreQuestion(kind, "x"),
      ]),
      // Removing a project (lib/projectpages.ts): with threads, without, its folder gone.
      removeQuestion("shop-site", 3, true),
      removeQuestion("shop-site", 0, true),
      removeQuestion("Spring sale page", 0, false),
      // …and with its folder and files offered, here and on another computer.
      removeQuestion("shop-site", 3, true, { dir: "C:\\Users\\sam\\Projects\\shop-site", computer: null }),
      removeQuestion("shop-site", 0, true, { dir: "/home/sam/projects/shop-site", computer: "Server" }),
      // A project's threads merged together (lib/projectwork.ts): Merge all, with and without a check; undoing a combining.
      mergeAllQuestion("main", [{ title: "Add dark mode", commitsFirst: true }], "cargo test"),
      mergeAllQuestion("main", [{ title: "One", commitsFirst: false }], null),
      undoQuestion(),
      // GitHub (lib/github.ts): an account removed; a repository made, private and public.
      removeGithubQuestion("Work"),
      createQuestion("sam-at-acme", "notes", true),
      createQuestion("sam-at-acme", "notes", false),
      // A project's servers (lib/servers.ts): an identity forgotten; a server removed here and on another computer.
      forgetIdentityQuestion("old-box"),
      removeServerQuestion("staging", null),
      removeServerQuestion("staging", "Server"),
      // This computer's secrets (lib/secrets.ts): a secret removed here and on another computer; the passphrase removed.
      removeSecretQuestion("api-token", null),
      removeSecretQuestion("api-token", "PC"),
      removePassphraseQuestion(),
      // Re-pointing a moved project folder (lib/projectrelocate.ts).
      relocateQuestion("/work/old", "/work/new", 0),
      relocateQuestion("/work/old", "/work/new", 3),
    ];
    for (const question of asked) {
      expect(question.title, JSON.stringify(question)).toMatch(/\?$/);
      expect(question.yes.trim(), question.title).not.toBe("");
      expect(question.yes, question.title).not.toMatch(/^(OK|Yes)$/);
      expect(question.body?.trim() ?? "", question.title).not.toBe("");
      for (const words of [question.title, question.body ?? "", question.yes]) expect(words).not.toMatch(/are you sure/i);
    }
    const answer: Answer = NO;
    expect(answer.yes).toBe(false);
  });
});
