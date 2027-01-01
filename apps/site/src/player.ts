/**
 * Draws the page at time `at`. `playedFrom` is set only for normal forward playback, because dragging and rewinding
 * must not fire sound cues.
 */
export type Draw = (at: number, playedFrom: number | undefined) => void;

/** How long a looping video rests on its last frame, so the result can be read. */
export const REST = 3000;

/** How much of the video must show for it to play. Low enough that it starts on a small screen. */
const ENOUGH = 0.25;

/** Owns the playhead. Everything on the page is drawn from the one time it reports. */
export class Player {
  /** Start again after the end. */
  loop = true;
  #at = 0;
  #playing = false;
  #rewind: { from: number; to: number; start: number; length: number } | undefined;
  #last: number | undefined;
  #frame = 0;
  #visible = true;
  #inView = false;
  /** The visitor paused, dragged or rewound it, or it ran out. From here only they start it again. */
  #held = false;
  #rested = 0;

  constructor(
    readonly duration: number,
    private readonly draw: Draw,
    private readonly changed: (playing: boolean) => void,
  ) {}

  get at(): number {
    return this.#at;
  }

  get playing(): boolean {
    return this.#playing;
  }

  toggle(): void {
    if (!this.#playing) return this.play();
    this.#held = true;
    this.pause();
  }

  play(): void {
    if (this.#at >= this.duration) this.#at = 0;
    this.#rested = 0;
    this.#held = false;
    this.#rewind = undefined;
    this.#playing = true;
    this.#announce();
    this.#schedule();
  }

  pause(): void {
    this.#playing = false;
    this.#rewind = undefined;
    this.#announce();
    this.#emit(undefined);
  }

  seek(at: number): void {
    this.#held = true;
    this.#at = Math.min(this.duration, Math.max(0, at));
    this.pause();
  }

  /** Run time backward to `to`, the way `vtcode revert` takes the session back. */
  travel(to: number, animate: boolean): void {
    if (!animate || to === this.#at) return this.seek(to);
    this.#held = true;
    this.#playing = false;
    const length = Math.min(1500, 500 + Math.abs(this.#at - to) / 20);
    this.#rewind = { from: this.#at, to, start: performance.now(), length };
    this.#announce();
    this.#schedule();
  }

  /** `share` of the video, 0 to 1, is on screen. It plays while enough shows; off-screen, nothing runs. */
  seen(share: number): void {
    this.#visible = share > 0;
    if (this.#visible) this.#schedule();
    const inView = share >= ENOUGH;
    if (inView === this.#inView) return;
    this.#inView = inView;
    if (this.#held) return;
    if (inView) this.play();
    else this.pause();
  }

  #announce(): void {
    this.changed(this.#playing);
  }

  #emit(playedFrom: number | undefined): void {
    this.draw(this.#at, playedFrom);
  }

  #schedule(): void {
    if (this.#frame || !this.#visible || !(this.#playing || this.#rewind)) return;
    this.#last = undefined;
    this.#frame = requestAnimationFrame(this.#tick);
  }

  readonly #tick = (now: number): void => {
    this.#frame = 0;
    if (!this.#visible) return;
    if (this.#rewind) {
      const { from, to, start, length } = this.#rewind;
      const progress = Math.min(1, Math.max(0, (now - start) / length));
      this.#at = from + (to - from) * (1 - (1 - progress) ** 3);
      if (progress === 1) {
        this.#rewind = undefined;
        this.#at = to;
        this.#announce();
      }
      this.#emit(undefined);
    } else if (this.#playing) {
      const from = this.#at;
      // A long gap means the tab slept; resume instead of jumping.
      const step = Math.min(100, now - (this.#last ?? now));
      if (from >= this.duration && this.loop) {
        this.#rested += step;
        if (this.#rested >= REST) {
          this.#rested = 0;
          this.#at = 0;
          this.#emit(undefined);
        }
      } else {
        this.#at = Math.min(this.duration, from + step);
        if (this.#at >= this.duration && !this.loop) {
          this.#playing = false;
          this.#held = true;
          this.#announce();
        }
        this.#emit(from);
      }
    }
    this.#last = now;
    if (this.#playing || this.#rewind) this.#frame = requestAnimationFrame(this.#tick);
  };
}
