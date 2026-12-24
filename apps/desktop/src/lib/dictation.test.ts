import { describe, expect, it } from "vitest";

import { FAILED_AUDIO_TTL_MS, isRetryableFailure } from "./dictation";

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
