import { describe, expect, it } from "vitest";

import {
  clearDictationCleanup,
  FAILED_AUDIO_TTL_MS,
  isRetryableFailure,
  undoCleanedWords,
} from "./dictation";
import { SHARED_SETTINGS } from "./shared";
import { VOICE } from "./settingstexts";
import { getState, setVoiceState } from "./store";

describe("dictation failed recording retry helper", () => {
  it("allows retry only for the matching box key before TTL expiry", () => {
    const now = 1_000_000;
    const entry = { key: "thread-1", expiresAt: now + FAILED_AUDIO_TTL_MS };

    expect(isRetryableFailure(entry, "thread-1", now)).toBe(true);
    expect(isRetryableFailure(entry, "thread-1", now + FAILED_AUDIO_TTL_MS - 1)).toBe(true);
    expect(isRetryableFailure(entry, "thread-1", now + FAILED_AUDIO_TTL_MS)).toBe(false);
    expect(isRetryableFailure(entry, "thread-2", now)).toBe(false);
    expect(isRetryableFailure(null, "thread-1", now)).toBe(false);
  });
});

describe("dictation grammar & spelling cleanup undo and settings wiring", () => {
  it("reverts the last occurrence of cleaned words back to raw words", () => {
    const undo = { raw: "check octet proto dot rs", cleaned: "Check Octet proto.rs." };

    expect(undoCleanedWords("Check Octet proto.rs.", undo)).toBe("check octet proto dot rs");
    expect(undoCleanedWords("Please Check Octet proto.rs. thanks", undo)).toBe(
      "Please check octet proto dot rs thanks",
    );
    expect(undoCleanedWords("Check Octet proto.rs. Check Octet proto.rs.", undo)).toBe(
      "Check Octet proto.rs. check octet proto dot rs",
    );
    expect(undoCleanedWords("something completely different", undo)).toBeNull();
    expect(undoCleanedWords("abc", { raw: "x", cleaned: "" })).toBeNull();
  });

  it("clears lastCleanup only for a matching key or when no key is given", () => {
    setVoiceState({
      lastCleanup: { key: "thread-1", raw: "hello world", cleaned: "Hello world." },
    });
    expect(getState().voice.lastCleanup?.key).toBe("thread-1");

    clearDictationCleanup("thread-2");
    expect(getState().voice.lastCleanup?.key).toBe("thread-1");

    clearDictationCleanup("thread-1");
    expect(getState().voice.lastCleanup).toBeNull();

    setVoiceState({
      lastCleanup: { key: "thread-9", raw: "a", cleaned: "A." },
    });
    clearDictationCleanup();
    expect(getState().voice.lastCleanup).toBeNull();
  });

  it("exposes voice_cleanup in shared settings and Voice settings texts", () => {
    expect(SHARED_SETTINGS.some((entry) => entry.name === "voice_cleanup")).toBe(true);
    expect(VOICE.cleanup.title).toBe("Clean up grammar and spelling");
    expect(VOICE.cleanup.needs).toBe("voice_cleanup");
  });
});
