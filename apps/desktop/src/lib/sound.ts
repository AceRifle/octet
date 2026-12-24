// Gentle Web Audio chime played when a thread finishes an answer (toggleable in Settings).

import { useSyncExternalStore } from "react";

export const FINISH_SOUND_KEY = "octet.sound.finish";

let cached: boolean | undefined;
const listeners = new Set<() => void>();

function notify(): void {
  for (const listener of listeners) listener();
}

function storage(): Storage | null {
  try {
    return typeof localStorage !== "undefined" ? localStorage : null;
  } catch {
    return null;
  }
}

function readStored(): boolean {
  const store = storage();
  if (!store) return true;
  try {
    return store.getItem(FINISH_SOUND_KEY) !== "off";
  } catch {
    return true;
  }
}

/** Whether the finish chime is enabled (defaults to true so it works out of the box). */
export function finishSoundEnabled(): boolean {
  const store = storage();
  if (store) {
    try {
      const raw = store.getItem(FINISH_SOUND_KEY);
      if (raw === "on" || raw === "off") return raw !== "off";
    } catch {
      // Fall back to in-memory state.
    }
  }
  return cached ?? readStored();
}

/** Persist the finish chime preference in memory + localStorage and notify subscribers. */
export function setFinishSoundEnabled(on: boolean): void {
  cached = on;
  const store = storage();
  if (store) {
    try {
      store.setItem(FINISH_SOUND_KEY, on ? "on" : "off");
    } catch {
      // Ignore storage errors.
    }
  }
  notify();
}

/** Subscribe to finish-chime changes (including synced updates from Connect). */
export function subscribeFinishSound(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** React hook for the current finish-chime preference. */
export function useFinishSound(): boolean {
  return useSyncExternalStore(subscribeFinishSound, finishSoundEnabled, finishSoundEnabled);
}

type AudioContextCtor = new () => AudioContext;

function audioContextCtor(): AudioContextCtor | null {
  const scope = globalThis as unknown as { AudioContext?: AudioContextCtor; webkitAudioContext?: AudioContextCtor };
  return scope.AudioContext ?? scope.webkitAudioContext ?? null;
}

/**
 * Play a gentle two-tone chime (C5 -> E5, ~260ms total, gain 0.12).
 * Returns `false` safely when Web Audio is unavailable or fails.
 */
export function playFinishSound(): boolean {
  const Ctor = audioContextCtor();
  if (!Ctor) return false;
  try {
    const ctx = new Ctor();
    const t0 = ctx.currentTime;

    const playNote = (freq: number, startOffset: number, duration: number) => {
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.type = "sine";
      osc.frequency.setValueAtTime(freq, t0 + startOffset);
      gain.gain.setValueAtTime(0.12, t0 + startOffset);
      gain.gain.exponentialRampToValueAtTime(0.0001, t0 + startOffset + duration);
      osc.connect(gain);
      gain.connect(ctx.destination);
      osc.start(t0 + startOffset);
      osc.stop(t0 + startOffset + duration);
    };

    // C5 (523.25 Hz) -> E5 (659.25 Hz), total ~260ms
    playNote(523.25, 0, 0.14);
    playNote(659.25, 0.1, 0.16);

    setTimeout(() => {
      void ctx.close?.().catch?.(() => undefined);
    }, 350);
    return true;
  } catch {
    return false;
  }
}
