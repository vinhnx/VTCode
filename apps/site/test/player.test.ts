import { afterEach, beforeEach, expect, test } from "bun:test";
import { Player, REST } from "../src/player";

let frame: ((now: number) => void) | undefined;
let now = 0;
const usual = globalThis.requestAnimationFrame;

beforeEach(() => {
  now = 0;
  globalThis.requestAnimationFrame = (callback) => {
    frame = callback;
    return 1;
  };
});
afterEach(() => { globalThis.requestAnimationFrame = usual; });

/** Runs frames of 50 ms for `length` ms. */
function run(length: number): void {
  for (let left = length; left >= 0; left -= 50, now += 50) {
    const callback = frame;
    frame = undefined;
    callback?.(now);
  }
}

test("loops by default: rests on the last frame, then starts again", () => {
  const player = new Player(1000, () => {}, () => {});
  player.play();
  run(1000 + REST - 100);
  expect([player.playing, player.at]).toEqual([true, 1000]);
  run(300);
  expect(player.playing).toBe(true);
  expect(player.at).toBeLessThan(400);
});

test("stops at the end with looping off, and plays again from the start", () => {
  const player = new Player(1000, () => {}, () => {});
  player.loop = false;
  player.play();
  run(1000 + REST * 2);
  expect([player.playing, player.at]).toEqual([false, 1000]);
  player.play();
  run(100);
  expect(player.playing).toBe(true);
  expect(player.at).toBeLessThan(200);
});

test("plays while enough of it shows, pauses when scrolled away, and resumes on return", () => {
  const player = new Player(1000, () => {}, () => {});
  const playingAfter = (share: number): boolean => {
    player.seen(share);
    return player.playing;
  };
  expect([0.24, 0.25, 0.1, 0, 1].map(playingAfter)).toEqual([false, true, false, false, true]);
});

test("what the visitor stopped stays stopped until they play it", () => {
  const stops: ((player: Player) => void)[] = [
    (player) => player.toggle(), (player) => player.seek(300), (player) => player.travel(0, true),
  ];
  for (const stop of stops) {
    const player = new Player(1000, () => {}, () => {});
    player.seen(1);
    run(200);
    stop(player);
    player.seen(0);
    player.seen(1);
    expect(player.playing).toBe(false);
    player.toggle();
    player.seen(0);
    player.seen(1);
    expect(player.playing).toBe(true);
  }
});

test("a video that ran out with looping off does not restart on return", () => {
  const player = new Player(1000, () => {}, () => {});
  player.loop = false;
  player.seen(1);
  run(1200);
  player.seen(0);
  player.seen(1);
  expect(player.playing).toBe(false);
});
