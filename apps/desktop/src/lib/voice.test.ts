import { describe, expect, it } from "vitest";

import type { Account, SpeechModel } from "./types";
import {
  accuracyLine,
  advance,
  appendWords,
  clock,
  dictationLanguage,
  downsample,
  fitting,
  IDLE,
  inOrder,
  languageAfter,
  languageList,
  languagesFrom,
  languageShort,
  matches,
  picks,
  preferredLanguages,
  quickLanguages,
  setupModel,
  speedLine,
  wantedLanguages,
  whereFrom,
  wordsFrom,
  insertWords,
  isCurrent,
  LANGUAGES,
  languageName,
  level,
  megabytes,
  micProblem,
  modelFor,
  MOST_MS,
  RATE,
  toBase64,
  type Dictation,
} from "./voice";

const MANY = ["en", "sv", "de", "fi", "fr", "es", "no"];

const model = (
  id: string,
  seconds: number,
  wrong: Record<string, number>,
  detects: boolean,
  languages: string[],
): SpeechModel => ({
  id,
  name: id,
  about: "",
  bytes: 1,
  licence: "",
  languages,
  detects,
  wrong,
  seconds,
  downloaded: false,
  partly: 0,
});

/** Nine models with their real figures; `have` names the ones on this computer. */
const list = (...have: string[]): SpeechModel[] =>
  [
    model("parakeet-unified-en-0.6b", 2.15, { en: 3.99 }, false, ["en"]),
    model("canary-180m-flash", 1.38, { en: 5.98 }, false, ["en", "de", "es", "fr"]),
    model("parakeet-ultra", 2.26, { en: 4.26, sv: 12.83 }, true, MANY),
    model("canary-1b-v2", 3.6, { en: 4.47, sv: 9.74 }, false, MANY),
    model("canary-qwen-2.5b", 11.95, { en: 3.58 }, false, ["en"]),
    model("parakeet-tdt_ctc-110m", 0.6, { en: 6.11 }, false, ["en"]),
    model("whisper-small", 5.12, { en: 6.51, sv: 23.1 }, true, MANY),
    model("whisper-large-v3-turbo", 20.98, { en: 4.38, sv: 8.72 }, true, MANY),
    model("whisper-base", 1.55, { en: 9.88, sv: 42.4 }, true, MANY),
  ].map((entry) => ({ ...entry, downloaded: have.includes(entry.id) }));

const badges = (language: string | null, preferred: string[], models = list()) =>
  Object.fromEntries(picks(models, language, preferred));

describe("the languages", () => {
  it("start with English and go on by name", () => {
    expect(LANGUAGES[0]).toEqual({ code: "en", name: "English" });
    const rest = LANGUAGES.slice(1).map((language) => language.name);
    expect(rest).toEqual([...rest].sort((a, b) => a.localeCompare(b, "en")));
    expect(LANGUAGES.length).toBeGreaterThanOrEqual(24);
    expect(new Set(LANGUAGES.map((language) => language.code)).size).toBe(LANGUAGES.length);
  });

  it("include the ones that were asked for", () => {
    const codes = LANGUAGES.map((language) => language.code);
    for (const code of ["sv", "no", "da", "fi", "de", "fr", "es", "it", "pt", "nl", "pl", "uk", "tr", "ar", "hi", "ja", "ko", "zh"]) {
      expect(codes).toContain(code);
    }
  });

  it("have a name, and a name for none", () => {
    expect(languageName("sv")).toBe("Swedish");
    expect(languageName(null)).toBe("Any language");
    // One that is not on the list is shown as it is.
    expect(languageName("xx")).toBe("xx");
  });

});

describe("where speech is turned into text", () => {
  it("is off until something was kept", () => {
    expect(whereFrom(null)).toEqual({ kind: "off" });
    expect(whereFrom("")).toEqual({ kind: "off" });
    expect(whereFrom('{"kind":"off"}')).toEqual({ kind: "off" });
  });

  it("reads back what was kept", () => {
    expect(whereFrom('{"kind":"computer"}')).toEqual({ kind: "computer" });
    expect(whereFrom('{"kind":"cloud","provider":"openai","account":"a1","model":null}')).toEqual({
      kind: "cloud",
      provider: "openai",
      account: "a1",
      model: null,
    });
    expect(whereFrom('{"kind":"cloud","provider":"openrouter","account":"a4","model":"some/model"}')).toEqual({
      kind: "cloud",
      provider: "openrouter",
      account: "a4",
      model: "some/model",
    });
    // A model that is missing is none.
    expect(whereFrom('{"kind":"cloud","provider":"xai","account":"a2"}')).toEqual({
      kind: "cloud",
      provider: "xai",
      account: "a2",
      model: null,
    });
    // Whatever else was kept beside it is dropped.
    expect(whereFrom('{"kind":"computer","account":"a1"}')).toEqual({ kind: "computer" });
  });

  it("is off for anything it does not understand", () => {
    for (const text of [
      "computer",
      "{",
      "null",
      "[]",
      '"computer"',
      "7",
      '{"kind":"elsewhere"}',
      '{"kind":"cloud"}',
      '{"kind":"cloud","provider":"someone","account":"a1","model":null}',
      '{"kind":"cloud","provider":"openai","model":null}',
      '{"kind":"cloud","provider":"openai","account":"","model":null}',
      '{"kind":"cloud","provider":"openai","account":7,"model":null}',
      '{"kind":"cloud","provider":"openrouter","account":"a4","model":7}',
    ]) {
      expect(whereFrom(text)).toEqual({ kind: "off" });
    }
  });

  it("takes only a service's own API keys, without an address of their own", () => {
    const account = (id: string, provider: string, more: Partial<Account> = {}): Account => ({
      id,
      provider,
      kind: "api_key",
      label: id,
      identity: null,
      usage: [],
      exhausted_until: null,
      paused: false,
      created_at: "",
      ...more,
    });
    const accounts = [
      account("plain", "openai-api"),
      account("null", "openai-api", { base_url: null }),
      account("blank", "openai-api", { base_url: "  " }),
      account("elsewhere", "openai-api", { base_url: "https://models.example/v1" }),
      account("subscription", "openai-api", { kind: "subscription" }),
      account("grok", "xai-api"),
      account("router", "openrouter"),
      account("codex", "codex", { kind: "subscription" }),
      account("compatible", "compatible", { base_url: "https://models.example/v1" }),
    ];
    const ids = (provider: "openai" | "xai" | "openrouter") => fitting(accounts, provider).map((entry) => entry.id);
    expect(ids("openai")).toEqual(["plain", "null", "blank"]);
    expect(ids("xai")).toEqual(["grok"]);
    expect(ids("openrouter")).toEqual(["router"]);
    expect(fitting([], "openai")).toEqual([]);
  });
});

describe("the languages of the computer", () => {
  it("are their base codes, each once, in order", () => {
    expect(preferredLanguages(["sv-SE", "en-US", "en"])).toEqual(["sv", "en"]);
    expect(preferredLanguages(["EN_us", "pt-BR"])).toEqual(["en", "pt"]);
    expect(preferredLanguages([])).toEqual([]);
    expect(preferredLanguages(["", "  "])).toEqual([]);
  });

  it("take both written forms of Norwegian as one", () => {
    expect(preferredLanguages(["nb-NO", "nn-NO", "no"])).toEqual(["no"]);
  });

  it("are three at most", () => {
    expect(preferredLanguages(["sv-SE", "en-GB", "de-DE", "fi-FI", "fr-FR"])).toEqual(["sv", "en", "de"]);
  });

  it("are what a model is wanted for when no language is chosen", () => {
    expect(wantedLanguages("sv", ["en"])).toEqual(["sv"]);
    expect(wantedLanguages(null, ["sv", "en"])).toEqual(["sv", "en"]);
    expect(wantedLanguages(null, [])).toEqual(["en"]);
  });
});

describe("the languages a person speaks", () => {
  it("are what was kept: offered ones, each once, five at most", () => {
    expect(languagesFrom('["en","sv"]', ["de"])).toEqual(["en", "sv"]);
    expect(languagesFrom('["sv","xx","sv",7,"en"]', [])).toEqual(["sv", "en"]);
    expect(languagesFrom('["en","sv","de","fi","fr","es","it"]', [])).toEqual(["en", "sv", "de", "fi", "fr"]);
  });

  it("are the computer's when nothing of use was kept", () => {
    for (const text of [null, "", "{", "null", '"sv"', '{"a":1}', "[]", '["xx",7]']) {
      expect(languagesFrom(text, ["sv", "en"])).toEqual(["sv", "en"]);
    }
    // Of the computer's, too, only the ones that are offered.
    expect(languagesFrom(null, ["tlh", "sv", "sv"])).toEqual(["sv"]);
  });

  it("are English when the computer names none either", () => {
    expect(languagesFrom(null, [])).toEqual(["en"]);
    expect(languagesFrom("[]", ["tlh"])).toEqual(["en"]);
  });

  it("give the language of a dictation", () => {
    // The one fixed beside the microphone, whatever is spoken.
    expect(dictationLanguage("de", ["en", "sv"])).toBe("de");
    expect(dictationLanguage("de", ["sv"])).toBe("de");
    // None fixed: the only one spoken; with several, worked out.
    expect(dictationLanguage(null, ["sv"])).toBe("sv");
    expect(dictationLanguage(null, ["en", "sv"])).toBeNull();
    expect(dictationLanguage(null, [])).toBeNull();
  });

  it("let go of the fixed language when one is added, or when it is taken off the list", () => {
    expect(languageAfter("en", ["en"], ["en", "sv"])).toBeNull();
    expect(languageAfter("en", ["en", "sv"], ["en"])).toBe("en");
    expect(languageAfter("sv", ["en", "sv"], ["en"])).toBeNull();
    // The same languages in another order: nothing was added.
    expect(languageAfter("en", ["en", "sv"], ["sv", "en"])).toBe("en");
    // A fixed one that was never on the list stays while none is added.
    expect(languageAfter("de", ["en", "sv"], ["en"])).toBe("de");
    expect(languageAfter(null, ["en"], ["en", "sv"])).toBeNull();
    expect(languageAfter(null, ["en", "sv"], ["en"])).toBeNull();
  });

  it("lead to a model for all of them", () => {
    const suggested = (spoken: string[]) => badges(dictationLanguage(null, spoken), spoken);
    expect(suggested(["en", "sv"])).toEqual({ "parakeet-ultra": "recommended" });
    expect(suggested(["sv"])).toEqual({ "canary-1b-v2": "recommended", "parakeet-ultra": "faster" });
    expect(suggested(["en"])).toEqual({ "parakeet-unified-en-0.6b": "recommended", "canary-180m-flash": "faster" });
    expect(setupModel(list(), dictationLanguage(null, ["en", "sv"]), ["en", "sv"])?.id).toBe("parakeet-ultra");
  });
});

describe("which speech models are suggested", () => {
  it("is one that tells Swedish and English apart when both are spoken", () => {
    expect(badges(null, ["sv", "en"])).toEqual({ "parakeet-ultra": "recommended" });
  });

  it("is the most accurate quick one for Swedish, and a faster one", () => {
    expect(badges("sv", ["en"])).toEqual({ "canary-1b-v2": "recommended", "parakeet-ultra": "faster" });
  });

  it("is the English model for English, and a faster one", () => {
    expect(badges("en", ["sv", "en"])).toEqual({
      "parakeet-unified-en-0.6b": "recommended",
      "canary-180m-flash": "faster",
    });
  });

  it("leaves out what cannot tell languages apart when none is chosen", () => {
    const expected = { "parakeet-unified-en-0.6b": "recommended", "parakeet-tdt_ctc-110m": "faster" };
    expect(badges(null, ["en"])).toEqual(expected);
    expect(badges(null, [])).toEqual(expected);
  });

  it("is nothing for a language no model knows, and for no models", () => {
    expect(badges("ja", ["en"])).toEqual({});
    expect(badges(null, ["ja", "en"])).toEqual({});
    expect(badges("en", ["en"], [])).toEqual({});
  });

  it("does not count a language a model knows but was not measured in", () => {
    // German: every model with it knows it, none has a figure.
    expect(badges("de", [])).toEqual({});
  });

  it("names a more accurate one when it is worth the wait", () => {
    const models = [
      model("quick", 2, { en: 6 }, false, ["en"]),
      model("careful", 8, { en: 4 }, false, ["en"]),
      model("slow", 12, { en: 2 }, false, ["en"]),
    ];
    // `careful` costs 4 + 0.5 × 5 = 6.5, more than `quick`; `slow` waits over ten seconds.
    expect(badges("en", [], models)).toEqual({ quick: "recommended", careful: "accurate" });
  });

  it("takes the quickest of the faster ones when none is quick enough", () => {
    const models = [
      model("only-good", 9, { en: 5 }, false, ["en"]),
      model("a", 7, { en: 8 }, false, ["en"]),
      model("b", 6, { en: 9 }, false, ["en"]),
    ];
    // None answers within five seconds, so the whole pool is weighed: 8, 10, 10.5.
    expect(badges("en", [], models)).toEqual({ "only-good": "recommended", b: "faster" });
  });

  it("falls back on the least wrong when nothing is good enough", () => {
    const models = [model("bad", 1, { sv: 42 }, true, ["sv", "en"]), model("worse", 0.5, { sv: 60 }, true, ["sv", "en"])];
    expect(badges("sv", [], models)).toEqual({ bad: "recommended" });
  });

  it("reads Norwegian whichever way a model spells it", () => {
    const models = [model("bokmal", 2, { nb: 9 }, true, ["nb", "en"]), model("other", 2, { en: 4 }, true, ["en", "sv"])];
    expect(badges("no", [], models)).toEqual({ bokmal: "recommended" });
  });
});

describe("which speech model a dictation uses", () => {
  it("is none when nothing is downloaded", () => {
    expect(modelFor("parakeet-ultra", list(), "sv", ["sv"])).toBeNull();
    expect(modelFor(null, list(), null, [])).toBeNull();
    expect(modelFor(null, [], "en", [])).toBeNull();
  });

  it("is the chosen one when it is downloaded", () => {
    expect(modelFor("whisper-base", list("whisper-base", "parakeet-ultra"), "sv", [])?.id).toBe("whisper-base");
    // A choice that is not downloaded does not count.
    expect(modelFor("whisper-base", list("parakeet-ultra"), "sv", [])?.id).toBe("parakeet-ultra");
  });

  it("is otherwise a suggested one: recommended, then faster", () => {
    const have = list("parakeet-ultra", "canary-1b-v2", "whisper-base");
    expect(modelFor(null, have, "sv", [])?.id).toBe("canary-1b-v2");
    expect(modelFor(null, list("parakeet-ultra", "whisper-base"), "sv", [])?.id).toBe("parakeet-ultra");
    expect(modelFor(null, have, null, ["sv", "en"])?.id).toBe("parakeet-ultra");
  });

  it("is otherwise the quickest that knows the wanted languages, then the quickest there is", () => {
    // Swedish: neither is suggested; both know it, `whisper-base` is quicker.
    expect(modelFor(null, list("whisper-small", "whisper-base"), "sv", [])?.id).toBe("whisper-base");
    // Swedish with only English models there: the quickest of them.
    expect(modelFor(null, list("canary-qwen-2.5b", "canary-180m-flash"), "sv", [])?.id).toBe("canary-180m-flash");
    // The one that knows Swedish goes before a quicker one that does not.
    expect(modelFor(null, list("whisper-small", "canary-180m-flash"), "sv", [])?.id).toBe("whisper-small");
  });

  it("offers the recommended one to someone who has none", () => {
    expect(setupModel(list(), null, ["sv", "en"])?.id).toBe("parakeet-ultra");
    expect(setupModel(list(), "sv", [])?.id).toBe("canary-1b-v2");
    expect(setupModel(list(), null, [])?.id).toBe("parakeet-unified-en-0.6b");
    expect(setupModel(list(), "ja", [])).toBeNull();
    expect(setupModel([], "en", [])).toBeNull();
  });

  it("lists every model: downloaded, then suggested, then from best to worst", () => {
    const order = inOrder(list("whisper-base"), "sv", []).map((entry) => entry.id);
    expect(order).toEqual([
      "whisper-base",
      "canary-1b-v2",
      "parakeet-ultra",
      // 8.72 + 0.5 × 17.98, then 23.1 + 0.5 × 2.12.
      "whisper-large-v3-turbo",
      "whisper-small",
      // Not measured for Swedish: by name.
      "canary-180m-flash",
      "canary-qwen-2.5b",
      "parakeet-tdt_ctc-110m",
      "parakeet-unified-en-0.6b",
    ]);
  });

  it("finds a model by its name or description, in any case", () => {
    const ultra: SpeechModel = { ...list()[2]!, name: "Parakeet Ultra", about: "Best accuracy across 25 European languages" };
    expect(matches(ultra, "")).toBe(true);
    expect(matches(ultra, "  ")).toBe(true);
    expect(matches(ultra, "PARAKEET")).toBe(true);
    expect(matches(ultra, " european ")).toBe(true);
    expect(matches(ultra, "whisper")).toBe(false);
  });

  it("says how many words a model gets wrong", () => {
    const [unified, , ultra] = list();
    expect(accuracyLine(ultra!, ["en", "sv"])).toBe("Words wrong: English 4 %, Swedish 13 %");
    expect(accuracyLine(ultra!, ["de"])).toBe("Words wrong: German not measured");
    expect(accuracyLine(unified!, ["en", "sv"])).toBe("Words wrong: English 4 %, does not know Swedish");
    expect(accuracyLine(ultra!, ["sv", "ja"])).toBe("Words wrong: Swedish 13 %, does not know Japanese");
  });

  it("says how long a model takes", () => {
    const [unified, flash, , , qwen, tiny] = list();
    expect(speedLine(unified!)).toBe("30 seconds of speech take about 2 seconds");
    expect(speedLine(flash!)).toBe("30 seconds of speech take about 1.4 seconds");
    expect(speedLine(qwen!)).toBe("30 seconds of speech take about 12 seconds");
    expect(speedLine(tiny!)).toBe("30 seconds of speech take about 0.6 seconds");
  });

  it("names languages in a sentence", () => {
    expect(languageList(["en"])).toBe("English");
    expect(languageList(["sv", "en"])).toBe("Swedish and English");
    expect(languageList(["sv", "en", "de"])).toBe("Swedish, English and German");
    expect(languageList([])).toBe("");
  });

  it("says how large one is", () => {
    expect(megabytes(190_085_487)).toBe("190 MB");
    expect(megabytes(59_707_625)).toBe("60 MB");
    expect(megabytes(1_200_000_000)).toBe("1.2 GB");
    expect(megabytes(0)).toBe("0 MB");
  });
});

describe("putting the words into the message", () => {
  it("puts them at the caret and leaves the caret after them", () => {
    expect(insertWords("", 0, "Hello there.")).toEqual({ text: "Hello there.", caret: 12 });
    expect(insertWords("Fix  now", 4, "the tests")).toEqual({ text: "Fix the tests now", caret: 13 });
  });

  it("adds a space before when the words would run into what is there", () => {
    expect(insertWords("Fix", 3, "the tests")).toEqual({ text: "Fix the tests", caret: 13 });
    expect(insertWords("Fix\n", 4, "the tests")).toEqual({ text: "Fix\nthe tests", caret: 13 });
    expect(insertWords("Fix ", 4, "the tests").text).toBe("Fix the tests");
  });

  it("adds a space after, but not before a closing mark or a space", () => {
    expect(insertWords("now", 0, "Do it")).toEqual({ text: "Do it now", caret: 5 });
    expect(insertWords("Fix .", 4, "the tests")).toEqual({ text: "Fix the tests.", caret: 13 });
    expect(insertWords("(see )", 5, "the tests").text).toBe("(see the tests)");
    expect(insertWords("a  b", 2, "and").text).toBe("a and b");
    for (const mark of ".,;:!?)") expect(insertWords(`a${mark}`, 1, "b").text).toBe(`a b${mark}`);
  });

  it("splits a word the caret is in rather than replace anything", () => {
    expect(insertWords("abcd", 2, "x")).toEqual({ text: "ab x cd", caret: 4 });
  });

  it("trims the words, and leaves the text alone when there are none", () => {
    expect(insertWords("Fix", 3, "  the tests \n")).toEqual({ text: "Fix the tests", caret: 13 });
    expect(insertWords("Fix", 2, "   ")).toEqual({ text: "Fix", caret: 2 });
    expect(insertWords("Fix", 1, "")).toEqual({ text: "Fix", caret: 1 });
  });

  it("keeps a caret that is out of range inside the text", () => {
    expect(insertWords("Fix", 99, "it")).toEqual({ text: "Fix it", caret: 6 });
    expect(insertWords("Fix", -4, "Now")).toEqual({ text: "Now Fix", caret: 3 });
  });

  it("appends with the same spacing", () => {
    expect(appendWords("", "Hello.")).toBe("Hello.");
    expect(appendWords("Fix", "the tests")).toBe("Fix the tests");
    expect(appendWords("Fix\n", "the tests")).toBe("Fix\nthe tests");
    expect(appendWords("Fix", "  ")).toBe("Fix");
  });
});

describe("making the sound ready", () => {
  it("copies sound that is at 16 kHz already, as 16-bit", () => {
    const out = downsample(new Float32Array([0, 0.5, -0.5, 1, -1]), RATE);
    expect([...out]).toEqual([0, 16384, -16384, 32767, -32768]);
  });

  it("averages the samples that fall into each one: a known ramp", () => {
    // 48 kHz is three samples to one.
    const ramp = new Float32Array([0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8]);
    const out = downsample(ramp, 48_000);
    expect(out.length).toBe(3);
    expect(out[0]).toBe(Math.round(0.1 * 32767));
    expect(out[1]).toBe(Math.round(0.4 * 32767));
    expect(out[2]).toBe(Math.round(0.7 * 32767));
  });

  it("clamps what is too loud", () => {
    expect([...downsample(new Float32Array([2, 2, 2, -3, -3, -3]), 48_000)]).toEqual([32767, -32768]);
    expect([...downsample(new Float32Array([1.5, -1.5]), RATE)]).toEqual([32767, -32768]);
  });

  it("gives the right length at the rates microphones have", () => {
    for (const rate of [48_000, 44_100, 96_000, 22_050, 8_000]) {
      for (const length of [0, 1, 441, 4410, 48_000, 44_100, 100_003]) {
        const out = downsample(new Float32Array(length), rate);
        expect(Math.abs(out.length - (length * RATE) / rate)).toBeLessThanOrEqual(1);
      }
    }
  });

  it("keeps a steady tone steady at 44.1 kHz", () => {
    const out = downsample(new Float32Array(44_100).fill(0.25), 44_100);
    expect(out.length).toBe(16_000);
    expect(out.every((sample) => sample === Math.round(0.25 * 32767))).toBe(true);
  });

  it("measures loudness between 0 and 1", () => {
    expect(level(new Float32Array(0))).toBe(0);
    expect(level(new Float32Array(128))).toBe(0);
    // Speech sits around the middle.
    const speech = level(new Float32Array(128).fill(0.1));
    expect(speech).toBeGreaterThan(0.3);
    expect(speech).toBeLessThan(0.7);
    // Louder is more, and it never goes past the end.
    expect(level(new Float32Array(128).fill(0.2))).toBeGreaterThan(speech);
    expect(level(new Float32Array(128).fill(-0.1))).toBe(speech);
    expect(level(new Float32Array(128).fill(1))).toBe(1);
    expect(level(new Float32Array(128).fill(5))).toBe(1);
  });

  it("writes the samples low byte first", () => {
    // 1 → 01 00, -2 → FE FF, 258 → 02 01.
    expect(toBase64(new Int16Array([1, -2, 258]))).toBe("AQD+/wIB");
    expect(toBase64(new Int16Array(0))).toBe("");
  });

  it("handles five minutes of sound, the same as in one piece", () => {
    const samples = new Int16Array((MOST_MS / 1000) * RATE);
    for (let index = 0; index < samples.length; index += 1) samples[index] = (index * 7919) % 65536 - 32768;
    const text = toBase64(samples);
    expect(text.length).toBe(Math.ceil((samples.length * 2) / 3) * 4);
    const back = atob(text);
    expect(back.length).toBe(samples.length * 2);
    // Around the places where one piece ends and the next begins, too.
    for (const index of [0, 1, 12_287, 12_288, 12_289, samples.length - 1]) {
      const low = back.charCodeAt(index * 2);
      const high = back.charCodeAt(index * 2 + 1);
      expect(((low | (high << 8)) << 16) >> 16).toBe(samples[index]);
    }
  });
});

describe("the time", () => {
  it("is shown in minutes and seconds", () => {
    expect(clock(0)).toBe("0:00");
    expect(clock(7_400)).toBe("0:07");
    expect(clock(83_000)).toBe("1:23");
    expect(clock(MOST_MS)).toBe("5:00");
    expect(clock(-50)).toBe("0:00");
  });

  it("ends a dictation after five minutes", () => {
    expect(MOST_MS).toBe(300_000);
  });
});

describe("a microphone that does not start", () => {
  it("gets a sentence that says what to do", () => {
    expect(micProblem("NotAllowedError")).toMatch(/^Windows is not letting Octet use the microphone\./);
    expect(micProblem("NotAllowedError")).toContain('"Let desktop apps access your microphone"');
    expect(micProblem("SecurityError")).toBe(micProblem("NotAllowedError"));
    expect(micProblem("NotFoundError")).toBe(
      "Octet found no microphone. Plug one in, or choose another under Settings → Voice.",
    );
    expect(micProblem("OverconstrainedError")).toBe(micProblem("NotFoundError"));
    expect(micProblem("NotReadableError")).toBe("The microphone is not answering. Another program may be using it.");
    expect(micProblem("AbortError")).toBe(micProblem("NotReadableError"));
    expect(micProblem("TypeError")).toBe("Octet could not start the microphone.");
    expect(micProblem("")).toBe("Octet could not start the microphone.");
  });
});

describe("the steps of a dictation", () => {
  const starting: Dictation = { phase: "starting", ticket: 1, key: "t1" };
  const listening: Dictation = { phase: "listening", ticket: 1, key: "t1", since: 500 };
  const transcribing: Dictation = { phase: "transcribing", ticket: 1, key: "t1" };

  it("goes from the press to the words", () => {
    let now = advance(IDLE, { type: "start", ticket: 1, key: "t1" });
    expect(now).toEqual(starting);
    now = advance(now, { type: "heard", ticket: 1, at: 500 });
    expect(now).toEqual(listening);
    now = advance(now, { type: "stop", ticket: 1 });
    expect(now).toEqual(transcribing);
    now = advance(now, { type: "answer", ticket: 1 });
    expect(now).toEqual(IDLE);
  });

  it("is idle again when the microphone does not start", () => {
    expect(advance(starting, { type: "failed", ticket: 1 })).toEqual(IDLE);
    // Not something that can happen once it listens.
    expect(advance(listening, { type: "failed", ticket: 1 })).toBe(listening);
  });

  it("can be thrown away at any point", () => {
    for (const now of [starting, listening, transcribing]) expect(advance(now, { type: "discard" })).toEqual(IDLE);
    expect(advance(IDLE, { type: "discard" })).toBe(IDLE);
  });

  it("does not start a second one while one is under way", () => {
    for (const now of [starting, listening, transcribing]) {
      expect(advance(now, { type: "start", ticket: 2, key: "t2" })).toBe(now);
    }
  });

  it("ignores steps that do not fit where it is", () => {
    expect(advance(starting, { type: "stop", ticket: 1 })).toBe(starting);
    expect(advance(starting, { type: "answer", ticket: 1 })).toBe(starting);
    expect(advance(listening, { type: "answer", ticket: 1 })).toBe(listening);
    expect(advance(listening, { type: "heard", ticket: 1, at: 900 })).toBe(listening);
    expect(advance(transcribing, { type: "stop", ticket: 1 })).toBe(transcribing);
  });

  it("drops the late answer of a dictation that was thrown away", () => {
    const thrown = advance(transcribing, { type: "discard" });
    expect(thrown).toEqual(IDLE);
    // The answer for ticket 1 arrives now: nobody is waiting for it.
    expect(isCurrent(thrown, 1)).toBe(false);
    expect(advance(thrown, { type: "answer", ticket: 1 })).toBe(thrown);
    // The same for a microphone that comes on after the dictation was thrown away.
    const early = advance(starting, { type: "discard" });
    expect(isCurrent(early, 1)).toBe(false);
    expect(advance(early, { type: "heard", ticket: 1, at: 700 })).toBe(early);
    expect(advance(early, { type: "failed", ticket: 1 })).toBe(early);
  });

  it("does not let the first dictation's answer disturb a second one", () => {
    // The first is thrown away while it is written down; a second is started.
    let now = advance(transcribing, { type: "discard" });
    now = advance(now, { type: "start", ticket: 2, key: "t2" });
    for (const second of [
      now,
      advance(now, { type: "heard", ticket: 2, at: 1_000 }),
      advance(advance(now, { type: "heard", ticket: 2, at: 1_000 }), { type: "stop", ticket: 2 }),
    ]) {
      expect(isCurrent(second, 1)).toBe(false);
      expect(isCurrent(second, 2)).toBe(true);
      expect(advance(second, { type: "answer", ticket: 1 })).toBe(second);
      expect(advance(second, { type: "stop", ticket: 1 })).toBe(second);
      expect(advance(second, { type: "heard", ticket: 1, at: 2_000 })).toBe(second);
      expect(advance(second, { type: "failed", ticket: 1 })).toBe(second);
    }
    // The second one's own answer still ends it.
    const writing = advance(advance(now, { type: "heard", ticket: 2, at: 1_000 }), { type: "stop", ticket: 2 });
    expect(advance(writing, { type: "answer", ticket: 2 })).toEqual(IDLE);
  });

  it("knows which dictation is under way", () => {
    expect(isCurrent(IDLE, 1)).toBe(false);
    expect(isCurrent(listening, 1)).toBe(true);
    expect(isCurrent(listening, 2)).toBe(false);
  });
});

describe("the quick language switch", () => {
  it("offers none and each language spoken, when there are several", () => {
    expect(quickLanguages(["en", "sv"], null)).toEqual([null, "en", "sv"]);
    expect(quickLanguages(["sv", "en", "de"], "en")).toEqual([null, "sv", "en", "de"]);
  });

  it("does not offer none when one language is spoken", () => {
    expect(quickLanguages(["sv"], null)).toEqual(["sv"]);
    expect(quickLanguages(["sv"], "sv")).toEqual(["sv"]);
  });

  it("adds the chosen language last when it is not one of those", () => {
    expect(quickLanguages(["en", "sv"], "de")).toEqual([null, "en", "sv", "de"]);
    expect(quickLanguages(["en"], "fi")).toEqual(["en", "fi"]);
  });

  it("writes a language in short", () => {
    expect(languageShort(null)).toBe("Auto");
    expect(languageShort("en")).toBe("EN");
    expect(languageShort("sv")).toBe("SV");
  });
});

describe("the person's own words", () => {
  it("takes one from each line, trimmed", () => {
    expect(wordsFrom("Octet\n  Codex  \nMy Project")).toEqual(["Octet", "Codex", "My Project"]);
    expect(wordsFrom("Octet\r\nCodex\r\n")).toEqual(["Octet", "Codex"]);
  });

  it("drops empty lines", () => {
    expect(wordsFrom("")).toEqual([]);
    expect(wordsFrom("\n   \n\t\n")).toEqual([]);
    expect(wordsFrom("\nOctet\n\n\nCodex\n")).toEqual(["Octet", "Codex"]);
  });

  it("keeps each word once, where it was first written", () => {
    expect(wordsFrom("Octet\nCodex\nOctet\n Codex ")).toEqual(["Octet", "Codex"]);
    // Written differently is another word: a name may be spelled both ways on purpose.
    expect(wordsFrom("octet\nOctet")).toEqual(["octet", "Octet"]);
  });
});
