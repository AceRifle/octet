import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { FINISH_SOUND_KEY, finishSoundEnabled, playFinishSound, setFinishSoundEnabled } from "./sound";

let store: Map<string, string>;

beforeEach(() => {
  store = new Map();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => store.get(key) ?? null,
    setItem: (key: string, value: string) => void store.set(key, value),
    removeItem: (key: string) => void store.delete(key),
  });
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("finish sound preference", () => {
  it("defaults to enabled and can be toggled off and back on", () => {
    expect(finishSoundEnabled()).toBe(true);
    setFinishSoundEnabled(false);
    expect(finishSoundEnabled()).toBe(false);
    expect(store.get(FINISH_SOUND_KEY)).toBe("off");
    setFinishSoundEnabled(true);
    expect(finishSoundEnabled()).toBe(true);
    expect(store.get(FINISH_SOUND_KEY)).toBe("on");
  });
});

describe("playFinishSound", () => {
  it("returns false safely when AudioContext is unavailable", () => {
    vi.stubGlobal("AudioContext", undefined);
    vi.stubGlobal("webkitAudioContext", undefined);
    expect(playFinishSound()).toBe(false);
  });

  it("synthesizes a two-tone chime when AudioContext is available", () => {
    const start = vi.fn();
    const stop = vi.fn();
    const connect = vi.fn();
    const setValueAtTime = vi.fn();
    const exponentialRampToValueAtTime = vi.fn();
    const close = vi.fn().mockResolvedValue(undefined);

    class FakeAudioContext {
      currentTime = 1;
      destination = {};
      createOscillator = vi.fn(() => ({
        type: "sine",
        frequency: { setValueAtTime },
        connect,
        start,
        stop,
      }));
      createGain = vi.fn(() => ({
        gain: { setValueAtTime, exponentialRampToValueAtTime },
        connect,
      }));
      close = close;
    }

    vi.stubGlobal("AudioContext", FakeAudioContext);
    expect(playFinishSound()).toBe(true);
    expect(start).toHaveBeenCalledTimes(2);
    expect(stop).toHaveBeenCalledTimes(2);
    expect(setValueAtTime).toHaveBeenCalledWith(523.25, expect.any(Number));
    expect(setValueAtTime).toHaveBeenCalledWith(659.25, expect.any(Number));
  });
});
