import type { Cue } from "./replay";

/** Small synthesized cues, no audio files. On by default, but a browser may hold them back until the visitor acts. */
export class Sound {
  readonly #context = new AudioContext();
  /** Every note passes through here, so turning sound off also silences notes already scheduled. */
  readonly #output = new GainNode(this.#context);
  #on = true;
  changed: () => void = () => {};

  constructor(private readonly cues: readonly Cue[]) {
    this.#output.connect(this.#context.destination);
    this.#context.addEventListener("statechange", () => this.changed());
  }

  get on(): boolean {
    return this.#on;
  }

  /** Wanted, but still held back by the browser. */
  get waiting(): boolean {
    return this.#on && this.#context.state !== "running";
  }

  /** Call from a click or key press: that is when browsers let sound start. */
  unlock(): void {
    if (this.waiting) void this.#context.resume();
  }

  /** The first press while the browser is holding sound back starts it, rather than turning it off. */
  toggle(): void {
    if (this.waiting) return this.unlock();
    this.#on = !this.#on;
    this.#output.gain.value = this.#on ? 1 : 0;
    this.unlock();
    this.changed();
  }

  /** Play every cue the playhead passed since the previous frame. */
  passed(from: number, to: number): void {
    // Notes given to a paused context would all sound at once when it starts.
    if (!this.#on || this.waiting) return;
    for (const cue of this.cues) {
      if (cue.at > to) break;
      if (cue.at >= from && cue.at < to) this.#play(cue.sound);
    }
  }

  #play(sound: Cue["sound"]): void {
    switch (sound) {
      case "tick":
        return this.#tone(1900, 0, 0.03, 0.05, "square");
      case "key":
        return this.#tone(170 + Math.random() * 70, 0, 0.035, 0.09, "triangle");
      case "fail":
        this.#tone(233, 0, 0.16, 0.07, "sine");
        return this.#tone(175, 0.11, 0.3, 0.07, "sine");
      case "pass":
        this.#tone(523, 0, 0.18, 0.06, "sine");
        return this.#tone(784, 0.09, 0.42, 0.06, "sine");
    }
  }

  #tone(frequency: number, delay: number, length: number, level: number, type: OscillatorType): void {
    const context = this.#context;
    const start = context.currentTime + delay;
    const oscillator = new OscillatorNode(context, { type, frequency });
    const gain = new GainNode(context, { gain: 0 });
    gain.gain.setValueAtTime(0, start);
    gain.gain.linearRampToValueAtTime(level, start + 0.004);
    gain.gain.exponentialRampToValueAtTime(0.0001, start + length);
    oscillator.connect(gain).connect(this.#output);
    oscillator.start(start);
    oscillator.stop(start + length);
  }
}
