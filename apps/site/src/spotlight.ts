interface Playable {
  play(): void;
  pause(): void;
}

/** How much of a video must show for it to play. Low enough that the first one starts on a small screen. */
const ENOUGH = 0.25;

/** Plays the video the visitor is looking at, one at a time, and leaves alone the ones they paused. */
export class Spotlight<T extends Playable> {
  #current: T | undefined;
  #inView: T | undefined;
  readonly #shares = new Map<T, number>();
  readonly #held = new Set<T>();

  /** `share` of `video`, 0 to 1, is on screen. The one showing most plays, once enough of it shows. */
  seen(video: T, share: number): void {
    this.#shares.set(video, share);
    let best: T | undefined;
    let most = 0;
    for (const [candidate, shown] of this.#shares) {
      if (shown >= ENOUGH && shown > most) [best, most] = [candidate, shown];
    }
    // A video the visitor started keeps playing beside a larger one until it has left the screen.
    const currentShows = this.#current !== undefined && (this.#shares.get(this.#current) ?? 0) > 0;
    if (best === this.#inView && (currentShows || best === undefined)) return;
    this.#inView = best;
    if (best && !this.#held.has(best)) best.play();
    else this.#current?.pause();
  }

  /** `video` started, whoever started it. */
  started(video: T): void {
    this.#held.delete(video);
    this.#take(video);
  }

  /** The visitor paused, dragged or rewound `video`. From here only they start it again. */
  hold(video: T): void {
    this.#held.add(video);
    this.#take(video);
  }

  /** `video` ran out with looping off. The other may be playing by now, so this only stops it from restarting. */
  ended(video: T): void {
    this.#held.add(video);
  }

  #take(video: T): void {
    const previous = this.#current;
    this.#current = video;
    if (previous !== video) previous?.pause();
  }
}
