import { beforeEach, expect, test } from "bun:test";
import { Sound } from "../src/sound";

let started = 0;
let state: "suspended" | "running" = "suspended";

const destination = {};
class FakeContext extends EventTarget {
  currentTime = 0;
  destination = destination;
  get state(): string {
    return state;
  }
  resume(): Promise<void> {
    state = "running";
    this.dispatchEvent(new Event("statechange"));
    return Promise.resolve();
  }
}
/** The node every note must go through to be heard. */
let output: FakeNode | undefined;
class FakeNode {
  gain = { value: 1, setValueAtTime() {}, linearRampToValueAtTime() {}, exponentialRampToValueAtTime() {} };
  connect(next: unknown): unknown {
    if (next === destination) output = this;
    return next;
  }
  start(): void {
    started += 1;
  }
  stop(): void {}
}
Object.assign(globalThis, { AudioContext: FakeContext, OscillatorNode: FakeNode, GainNode: FakeNode });

const cues = [{ at: 10, sound: "tick" }, { at: 20, sound: "tick" }] as const;

beforeEach(() => {
  started = 0;
  state = "suspended";
});

test("sound is on by default and plays each passed cue once when the browser allows it", () => {
  state = "running";
  const sound = new Sound(cues);
  expect([sound.on, sound.waiting]).toEqual([true, false]);
  sound.passed(0, 20);
  expect(started).toBe(1);
  sound.passed(20, 30);
  expect(started).toBe(2);
});

test("cues passed while the browser holds sound back are dropped, not saved up", () => {
  const sound = new Sound(cues);
  sound.passed(0, 15);
  expect([sound.waiting, started]).toEqual([true, 0]);
  sound.unlock();
  expect([sound.waiting, started]).toEqual([false, 0]);
  sound.passed(15, 30);
  expect(started).toBe(1);
});

test("the first press starts held-back sound, the next turns it off, and later clicks leave it off", () => {
  const sound = new Sound(cues);
  let changes = 0;
  sound.changed = () => { changes += 1; };
  sound.toggle();
  expect([sound.on, sound.waiting, changes]).toEqual([true, false, 1]);
  sound.toggle();
  sound.unlock();
  sound.passed(0, 30);
  expect([sound.on, sound.waiting, started, changes]).toEqual([false, false, 0, 2]);
});

test("turning sound off silences notes that are already playing or scheduled", () => {
  state = "running";
  const sound = new Sound(cues);
  sound.passed(0, 30);
  expect(output?.gain.value).toBe(1);
  sound.toggle();
  expect(output?.gain.value).toBe(0);
  sound.toggle();
  expect(output?.gain.value).toBe(1);
});
