// Runs beside the page's sound: hands what the microphone hears to the page,
// a piece at a time. The page keeps it in memory only (`src/lib/recorder.ts`).
// A file of its own because the page may only run scripts it was shipped with.

const PIECE = 2048;

class OctetVoice extends AudioWorkletProcessor {
  constructor() {
    super();
    this.piece = new Float32Array(PIECE);
    this.filled = 0;
    this.over = false;
    // The page says when it has heard enough: hand over what is left, then say so.
    this.port.onmessage = () => {
      this.over = true;
      this.hand();
      this.port.postMessage(null);
    };
  }

  hand() {
    if (this.filled === 0) return;
    const out = this.piece.slice(0, this.filled);
    this.filled = 0;
    this.port.postMessage(out, [out.buffer]);
  }

  process(inputs) {
    if (this.over) return false;
    const channel = inputs[0] && inputs[0][0];
    if (!channel) return true;
    let at = 0;
    while (at < channel.length) {
      const room = Math.min(PIECE - this.filled, channel.length - at);
      this.piece.set(channel.subarray(at, at + room), this.filled);
      this.filled += room;
      at += room;
      if (this.filled === PIECE) this.hand();
    }
    return true;
  }
}

registerProcessor("octet-voice", OctetVoice);
