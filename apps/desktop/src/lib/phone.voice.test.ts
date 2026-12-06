// Dictation in the phone app (stage 4 T8): the phone records, and the
// computer that stands in writes the recording down (`dictation_put`, then
// `dictation_write`). Each case is a page of its own against the stand-in
// playing the phone's program (`?phone`).

import { describe, expect, it, vi } from "vitest";

import { kindOf, openPhone, outsideContract, phoneSwitches, tick, until, type PhonePage } from "./phone.fixture";
import { CHOSEN_KEY, dictationGoesTo, noSpeechModelOn, speechModelsOn } from "./phone";
import { micProblem } from "./voice";
import { ATTACHMENT_PUT_PIECE, type Request } from "./types";

vi.setConfig({ testTimeout: 20_000 });

const PC = "d_thispc7k2m9q";
/** The speech model PC has downloaded in the stand-in. */
const MODEL = "parakeet-unified-en-0.6b";

/** What the page sent for dictation, in order, with the machine. */
const dictation = (page: PhonePage) =>
  page.sent.filter((entry) => kindOf(entry.req).startsWith("dictation_") || kindOf(entry.req).endsWith("speech_models"));

const body = <K extends string>(req: Request, kind: K): Record<string, unknown> =>
  (req as unknown as Record<K, Record<string, unknown>>)[kind];

/** What a person reads of Settings (first paint only). */
async function settingsText(): Promise<string> {
  vi.stubGlobal("self", globalThis);
  const React = await import("react");
  const { renderToString } = await import("react-dom/server");
  const html = renderToString(React.createElement((await import("../components/SettingsView")).SettingsView));
  const said = [...html.matchAll(/\b(?:title|aria-label|placeholder|alt|value|label)="([^"]*)"/g)].map((match) => match[1]);
  return [html.replace(/<!-- -->/g, "").replace(/<[^>]+>/g, " "), ...said]
    .join(" ")
    .replace(/&#x27;/g, "'")
    .replace(/&quot;/g, '"')
    .replace(/&amp;/g, "&")
    .replace(/\s+/g, " ");
}

describe("a recording on a phone", () => {
  it("goes to the machine that stands in in pieces, one after the other, and comes back as its text", async () => {
    const page = await openPhone("?phone", new Map([[CHOSEN_KEY, PC]]));
    const { api, store } = page;
    expect(store.standInOf(store.getState())?.id).toBe(PC);
    page.sent.length = 0;
    // Two whole pieces and a bit.
    const audio = "QUJD".repeat((ATTACHMENT_PUT_PIECE * 2) / 4) + "RUZH";
    const text = await api.voiceTranscribe(MODEL, "en", ["Octet"], audio);
    expect(text).toBe("This is what PC heard.");

    const sent = dictation(page);
    expect(sent.map((entry) => kindOf(entry.req))).toEqual(["dictation_put", "dictation_put", "dictation_put", "dictation_write"]);
    expect(sent.every((entry) => entry.machine === PC)).toBe(true);
    const pieces = sent.slice(0, 3).map((entry) => body(entry.req, "dictation_put"));
    expect(pieces.map((piece) => piece.index)).toEqual([0, 1, 2]);
    expect(pieces.map((piece) => (piece.data as string).length)).toEqual([ATTACHMENT_PUT_PIECE, ATTACHMENT_PUT_PIECE, 4]);
    expect(pieces.map((piece) => piece.data).join("")).toBe(audio);
    const id = pieces[0]!.id as string;
    expect(id).toMatch(/^[A-Za-z0-9_-]{1,64}$/);
    expect(pieces.every((piece) => piece.id === id)).toBe(true);
    expect(body(sent[3]!.req, "dictation_write")).toEqual({
      id,
      place: { computer: { model: MODEL } },
      language: "en",
      words: ["Octet"],
    });
    // The next recording has a name of its own.
    page.sent.length = 0;
    await api.voiceTranscribe(MODEL, null, [], "QUJD");
    expect(body(dictation(page)[0]!.req, "dictation_put").id).not.toBe(id);
    expect(outsideContract(page.used)).toEqual([]);
  });

  it("is nothing at all when nothing was recorded", async () => {
    const page = await openPhone("?phone", new Map([[CHOSEN_KEY, PC]]));
    page.sent.length = 0;
    expect(await page.api.voiceTranscribe(MODEL, null, [], "")).toBe("");
    expect(dictation(page)).toEqual([]);
  });

  it("goes to a service through the machine that stands in, with the API key of an account there", async () => {
    const page = await openPhone("?phone", new Map([[CHOSEN_KEY, PC]]));
    const { api, store } = page;
    const key = store.getState().accounts.find((account) => account.kind === "api_key" && account.provider === "openrouter");
    expect(key).toBeDefined();
    page.sent.length = 0;
    expect(await api.voiceTranscribeCloud("openrouter", key!.id, "some/model", null, [], "QUJD")).toBe("This is what PC heard.");
    const write = dictation(page).find((entry) => kindOf(entry.req) === "dictation_write")!;
    expect(write.machine).toBe(PC);
    expect(body(write.req, "dictation_write").place).toEqual({
      service: { provider: "openrouter", account: key!.id, model: "some/model" },
    });
    // An account that is not one of the service's API keys there: that machine's sentence.
    await expect(api.voiceTranscribeCloud("openai", "nobody", null, null, [], "QUJD")).rejects.toThrow(
      "That account cannot be used for dictation with OpenAI. Choose another in Settings → Voice.",
    );
  });

  it("is given up at the machine it went to, and answers Stopped.", async () => {
    const page = await openPhone("?phone", new Map([[CHOSEN_KEY, PC]]));
    const { api } = page;
    page.sent.length = 0;
    const writing = api.voiceTranscribe(MODEL, null, [], "QUJD");
    const caught = writing.catch((err: unknown) => (err instanceof Error ? err.message : String(err)));
    await until(() => dictation(page).some((entry) => kindOf(entry.req) === "dictation_write"), "the recording was never written down");
    await api.voiceStop();
    expect(await caught).toBe("Stopped.");
    const sent = dictation(page);
    const id = body(sent[0]!.req, "dictation_put").id;
    const stop = sent.find((entry) => kindOf(entry.req) === "dictation_stop");
    expect(stop?.machine).toBe(PC);
    expect(body(stop!.req, "dictation_stop")).toEqual({ id });
    // Nothing is under way any more: a second stop sends nothing.
    const before = page.sent.length;
    await api.voiceStop();
    expect(page.sent.length).toBe(before);
  });

  it("stays with the machine it started on when another one stands in meanwhile", async () => {
    const page = await openPhone("?phone", new Map([[CHOSEN_KEY, PC]]));
    const { api, store, mock } = page;
    page.sent.length = 0;
    const writing = api.voiceTranscribe(MODEL, null, [], "QUJD");
    await until(() => dictation(page).some((entry) => kindOf(entry.req) === "dictation_write"), "the recording was never written down");
    store.chooseStandIn(mock.MOCK_SERVER);
    await until(() => store.standInOf(store.getState())?.id === mock.MOCK_SERVER, "Server never stood in");
    expect(await writing).toBe("This is what PC heard.");
    expect(dictation(page).every((entry) => entry.machine === PC)).toBe(true);
  });
});

describe("speech models on a phone", () => {
  it("are the list of the machine that stands in, and are not downloaded or removed from here", async () => {
    const page = await openPhone();
    const { api, mock } = page;
    page.sent.length = 0;
    const models = await api.voiceModels();
    expect(models.length).toBeGreaterThan(0);
    // Server has none.
    expect(models.some((model) => model.downloaded)).toBe(false);
    expect(dictation(page).map((entry) => [kindOf(entry.req), entry.machine])).toEqual([["speech_models", mock.MOCK_SERVER]]);
    await expect(api.voiceDownload(models[0]!.id)).rejects.toThrow("Speech models are downloaded and removed on the computer itself.");
    await expect(api.voiceRemove(models[0]!.id)).rejects.toThrow("Speech models are downloaded and removed on the computer itself.");
    // A computer without it: its own sentence (the microphone button says a phone's first, below).
    await expect(api.voiceTranscribe(MODEL, null, [], "QUJD")).rejects.toThrow(
      "That speech model is not downloaded yet. Download it in Settings → Voice.",
    );
  });

  it("are what the microphone button looks at first: none there, Settings → Voice and that machine's sentence", async () => {
    const page = await openPhone();
    const { store } = page;
    const dictation_ = await import("./dictation");
    await until(() => store.can(store.getState(), "dictation"), "Server's capabilities never arrived");
    dictation_.setWhere({ kind: "computer" });
    page.sent.length = 0;
    dictation_.toggleDictation("new");
    await until(() => store.getState().toasts.length > 0, "nothing was said");
    expect(store.getState().toasts.map((toast) => toast.text)).toEqual([noSpeechModelOn("Server")]);
    expect(store.getState().settingsTab).toBe("voice");
    // The set-up dialog of a computer is not shown, nothing was recorded or sent but the list.
    expect(store.getState().voice.settingUp).toBe(false);
    expect(store.getState().voice.dictation.phase).toBe("idle");
    expect(dictation(page).map((entry) => kindOf(entry.req))).toEqual(["speech_models"]);
  });
});

describe("dictating on a phone, from the microphone button", () => {
  it("records, has PC write it down, and puts the words into the message", async () => {
    const page = await openPhone("?phone", new Map([[CHOSEN_KEY, PC]]));
    const { store } = page;
    const dictation_ = await import("./dictation");
    await until(() => store.can(store.getState(), "dictation"), "PC's capabilities never arrived");
    dictation_.setWhere({ kind: "computer" });
    const written: string[] = [];
    const away = dictation_.showBox("new", (words) => written.push(words));
    dictation_.toggleDictation("new");
    await until(() => store.getState().voice.dictation.phase === "listening", "the microphone never went on");
    dictation_.toggleDictation("new");
    await until(() => written.length > 0, "nothing was written down");
    away();
    expect(written).toEqual(["This is what PC heard."]);
    expect(store.getState().toasts).toEqual([]);
    expect(dictation(page).filter((entry) => kindOf(entry.req) !== "speech_models").every((entry) => entry.machine === PC)).toBe(true);
    expect(outsideContract(page.used)).toEqual([]);
  });

  it("is thrown away while it listens when the app goes to the background, and not once it is written down", async () => {
    const page = await openPhone("?phone", new Map([[CHOSEN_KEY, PC]]));
    const { store } = page;
    const dictation_ = await import("./dictation");
    await until(() => store.can(store.getState(), "dictation"), "PC's capabilities never arrived");
    dictation_.setWhere({ kind: "computer" });
    const written: string[] = [];
    const away = dictation_.showBox("new", (words) => written.push(words));

    dictation_.toggleDictation("new");
    await until(() => store.getState().voice.dictation.phase === "listening", "the microphone never went on");
    page.sent.length = 0;
    dictation_.dictationHidden();
    expect(store.getState().voice.dictation.phase).toBe("idle");
    await tick(100);
    expect(dictation(page)).toEqual([]);

    dictation_.toggleDictation("new");
    await until(() => store.getState().voice.dictation.phase === "listening", "the microphone never went on again");
    dictation_.toggleDictation("new");
    await until(() => store.getState().voice.dictation.phase === "transcribing", "it was never written down");
    dictation_.dictationHidden();
    expect(store.getState().voice.dictation.phase).toBe("transcribing");
    await until(() => written.length > 0, "nothing was written down");
    away();
    expect(written).toEqual(["This is what PC heard."]);
  });
});

describe("a machine that cannot write a recording down", () => {
  it("an older Octet: the microphone and Settings → Voice stay out", async () => {
    const page = await openPhone();
    const { store } = page;
    const { dictationOffered } = await import("./phone");
    await until(() => store.can(store.getState(), "dictation"), "Server's capabilities never arrived");
    expect(dictationOffered(store.can(store.getState(), "dictation"))).toBe(true);
    phoneSwitches().oldServer(true);
    phoneSwitches().pc("off");
    // (Server stands in already; its capabilities are asked again when it comes back.)
    phoneSwitches().server("off");
    await tick(100);
    phoneSwitches().server("on");
    await until(
      () => store.getState().capabilities !== null && !store.can(store.getState(), "services"),
      "Server's capabilities never arrived again",
    );
    expect(store.can(store.getState(), "dictation")).toBe(false);
    expect(dictationOffered(false)).toBe(false);
    vi.stubGlobal("self", globalThis);
    const React = await import("react");
    const { renderToString } = await import("react-dom/server");
    expect(renderToString(React.createElement((await import("../App")).App))).not.toContain("Dictate");
    expect(await settingsText()).not.toContain("Voice");
  });

  it("a device that may only look: the machine refuses to take it", async () => {
    const page = await openPhone();
    const { api, store } = page;
    phoneSwitches().rights("look");
    await until(() => store.getState().connect?.rights === "look", "the rights never changed");
    // The list may be looked at; a recording is something done there.
    expect((await api.voiceModels()).length).toBeGreaterThan(0);
    await expect(api.voiceTranscribe(MODEL, null, [], "QUJD")).rejects.toThrow(
      "This device may only look at Server. Nothing can be changed there from here.",
    );
  });
});

describe("the words for dictation on a phone", () => {
  it("name the computer, never 'this computer', and say where the sound goes", async () => {
    const page = await openPhone();
    const { store } = page;
    await until(() => store.can(store.getState(), "dictation"), "Server's capabilities never arrived");
    const dictation_ = await import("./dictation");
    dictation_.setWhere({ kind: "computer" });
    store.openSettings("voice");
    await tick(50);
    const text = await settingsText();
    expect(text).toContain(dictationGoesTo("Server"));
    expect(text).toContain(speechModelsOn("Server"));
    expect(text).toContain("On Server");
    // The heading above it in the list (Android shows it): not "On a device".
    expect(text).toContain("With its own speech model");
    expect(text).not.toContain("On a device");
    expect(text).toContain("the recording goes to Server through your Connect and is turned into text there. Octet never saves it.");
    expect(text).not.toMatch(/\bthis (?:computer|PC)\b/i);
    // No microphone of a computer to choose.
    expect(text).not.toContain("The computer's default");
  });

  it("say that the computer sends the recording on to a service", async () => {
    const page = await openPhone("?phone", new Map([[CHOSEN_KEY, PC]]));
    const { store } = page;
    await until(() => store.can(store.getState(), "dictation"), "PC's capabilities never arrived");
    const dictation_ = await import("./dictation");
    dictation_.setWhere({ kind: "cloud", provider: "openrouter", account: "a4", model: "some/model" });
    store.openSettings("voice");
    await tick(50);
    const text = await settingsText();
    expect(text).toContain("After you stop talking, PC sends the recording to OpenRouter");
    expect(text).toContain("the recording goes to PC through your Connect, and from there to OpenRouter. Octet never saves it.");
    expect(text).not.toContain("Octet sends the recording");
  });

  it("beside the message box name no key and say tap, while a computer's stay as they were", async () => {
    const dictationLabels = async () => {
      vi.stubGlobal("self", globalThis);
      const React = await import("react");
      const { renderToString } = await import("react-dom/server");
      const html = renderToString(React.createElement((await import("../App")).App));
      return [...html.matchAll(/\b(?:title|aria-label)="([^"]*)"/g)]
        .map((match) => match[1]!.replace(/&#x27;/g, "'"))
        .filter((label) => /Dictat|Stop and write|Throw away|More composer controls/.test(label));
    };

    const page = await openPhone();
    const { store } = page;
    await until(() => store.can(store.getState(), "dictation"), "Server's capabilities never arrived");
    store.selectThread(null);
    const phone = await dictationLabels();
    expect(phone).toContain("Dictate");
    // The language is chosen in the footer's "…" menu (lib/composerbar.ts), which is there;
    // its heading says the language as languageSwitchLabel does (checked below).
    expect(phone).toContain("More composer controls");
    expect(phone.filter((label) => /Ctrl|click/i.test(label))).toEqual([]);

    // A computer: the same words, letter for letter, as before.
    const { openWithOthers } = await import("./others.fixture");
    const computer = await openWithOthers();
    computer.store.selectThread(null);
    const there = await dictationLabels();
    expect(there).toContain("Dictate (Ctrl+M)");
    expect(there).toContain("More composer controls");

    // The labels themselves, in both kinds of window.
    const { micLabel, throwAwayLabel, languageSwitchLabel } = await import("./voice");
    expect([micLabel(false, true), micLabel(true, true), throwAwayLabel(true), languageSwitchLabel("Swedish", false)]).toEqual([
      "Dictate (Ctrl+M)",
      "Stop and write it down (Ctrl+M)",
      "Throw away (Esc)",
      "Dictation language: Swedish (click to change)",
    ]);
    expect([micLabel(false, false), micLabel(true, false), throwAwayLabel(false), languageSwitchLabel("Swedish", true)]).toEqual([
      "Dictate",
      "Stop and write it down",
      "Throw away",
      "Dictation language: Swedish (tap to change)",
    ]);
  });

  it("say what Android needs for the microphone", () => {
    expect(micProblem("NotAllowedError", true)).toBe(
      "Android is not letting Octet use the microphone. Open Android's Settings → Apps → Octet → Permissions → Microphone, and allow it.",
    );
    expect(micProblem("NotFoundError", true)).toBe("Octet found no microphone on this phone.");
    expect(micProblem("NotReadableError", true)).toBe("The microphone is not answering. Another app may be using it.");
    expect(micProblem("Whatever", true)).toBe("Octet could not start the microphone.");
    expect(noSpeechModelOn("PC")).toBe("PC has no speech model yet. Download one in Octet on PC, under Settings → Voice.");
  });
});
