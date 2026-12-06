// The microphone. What it hears is kept in memory while a dictation lasts
// and handed to whoever asked; it is never written anywhere.

import { downsample, level } from "./voice";

export interface Recording {
  /** Stop listening; resolves with 16 kHz, one channel, 16-bit. */
  stop(): Promise<Int16Array>;
  /** Stop and throw the sound away. */
  cancel(): void;
}

/** A microphone of this computer, for choosing one in Settings → Voice. */
export interface Microphone {
  /** What the recorder is told to use. */
  id: string;
  /** Its name, or `Microphone 2` while the browser does not give names. */
  name: string;
}

/**
 * The microphones the browser knows. It gives neither names nor usable ids
 * before a recording was allowed: those entries are left out, so the list is
 * empty until then.
 */
export async function microphones(): Promise<Microphone[]> {
  if (!navigator.mediaDevices?.enumerateDevices) return [];
  const devices = await navigator.mediaDevices.enumerateDevices();
  return (
    devices
      // "default" and "communications" are Windows' own choices again, not further microphones.
      .filter((device) => device.kind === "audioinput" && !["", "default", "communications"].includes(device.deviceId))
      .map((device, index) => ({ id: device.deviceId, name: device.label.trim() || `Microphone ${index + 1}` }))
  );
}

/** The script that hands the sound to the page (`public/voice-worklet.js`). */
const WORKLET = "voice-worklet.js";
/** The meter is told this often at most, in milliseconds. */
const LEVEL_EVERY = 66;
/** How long to wait for the last piece of sound after stopping. */
const LAST_PIECE_MS = 300;

function open(deviceId: string | null): Promise<MediaStream> {
  if (!navigator.mediaDevices?.getUserMedia) {
    return Promise.reject(new DOMException("This page cannot reach a microphone.", "NotSupportedError"));
  }
  return navigator.mediaDevices.getUserMedia({
    audio: {
      deviceId: deviceId ? { exact: deviceId } : undefined,
      channelCount: 1,
      noiseSuppression: true,
      autoGainControl: true,
    },
  });
}

/**
 * Start listening. `deviceId`: the microphone to use, `null` for the
 * computer's own choice. Rejects with what the browser said, unchanged.
 */
export async function record(deviceId: string | null, onLevel: (level: number) => void): Promise<Recording> {
  let stream: MediaStream;
  try {
    stream = await open(deviceId);
  } catch (err) {
    // The microphone that was chosen is gone: the computer's own will do.
    if (deviceId === null || !(err instanceof DOMException) || err.name !== "OverconstrainedError") throw err;
    stream = await open(null);
  }

  let context: AudioContext | null = null;
  const release = () => {
    for (const track of stream.getTracks()) track.stop();
    if (context && context.state !== "closed") void context.close().catch(() => undefined);
  };

  let node: AudioWorkletNode;
  try {
    context = new AudioContext();
    await context.audioWorklet.addModule(WORKLET);
    if (context.state === "suspended") await context.resume();
    node = new AudioWorkletNode(context, "octet-voice", { numberOfInputs: 1, numberOfOutputs: 1, channelCount: 1 });
    context.createMediaStreamSource(stream).connect(node);
    // The script writes nothing out, so this is silence; being connected keeps it running.
    node.connect(context.destination);
  } catch (err) {
    release();
    throw err;
  }

  const rate = context.sampleRate;
  let pieces: Float32Array[] = [];
  let told = 0;
  let ended = false;
  /** Called when the script has handed over its last piece. */
  let last: (() => void) | null = null;

  node.port.onmessage = (event: MessageEvent<Float32Array | null>) => {
    if (event.data === null) return last?.();
    if (ended && last === null) return;
    pieces.push(event.data);
    const now = performance.now();
    if (!ended && now - told >= LEVEL_EVERY) {
      told = now;
      onLevel(level(event.data));
    }
  };

  return {
    stop: async () => {
      if (ended) return new Int16Array(0);
      ended = true;
      await new Promise<void>((resolve) => {
        const timer = setTimeout(resolve, LAST_PIECE_MS);
        last = () => {
          clearTimeout(timer);
          resolve();
        };
        node.port.postMessage("stop");
      });
      last = null;
      release();
      const joined = new Float32Array(pieces.reduce((sum, piece) => sum + piece.length, 0));
      let at = 0;
      for (const piece of pieces) {
        joined.set(piece, at);
        at += piece.length;
      }
      pieces = [];
      return downsample(joined, rate);
    },
    cancel: () => {
      ended = true;
      pieces = [];
      node.port.onmessage = null;
      release();
    },
  };
}
