import { expect, test } from "bun:test";
import { Spotlight } from "../src/spotlight";

function setup() {
  const spotlight = new Spotlight<Fake>();
  class Fake {
    playing = false;
    play(): void {
      this.playing = true;
      spotlight.started(this);
    }
    pause(): void {
      this.playing = false;
    }
    /** The visitor pressing Pause. */
    stop(): void {
      this.pause();
      spotlight.hold(this);
    }
  }
  const app = new Fake();
  const terminal = new Fake();
  const scroll = (appShare: number, terminalShare: number): boolean[] => {
    spotlight.seen(app, appShare);
    spotlight.seen(terminal, terminalShare);
    return [app.playing, terminal.playing];
  };
  return { spotlight, app, terminal, scroll };
}

test("the video in view plays, stops when scrolled away, and resumes on return", () => {
  const { scroll } = setup();
  expect(scroll(1, 0)).toEqual([true, false]);
  expect(scroll(0.24, 0.2)).toEqual([false, false]);
  expect(scroll(0.25, 0.2)).toEqual([true, false]);
  expect(scroll(0.1, 0.9)).toEqual([false, true]);
  expect(scroll(0.9, 0.1)).toEqual([true, false]);
});

test("with both fully in view only the first plays", () => {
  const { scroll } = setup();
  expect(scroll(1, 1)).toEqual([true, false]);
});

test("starting one video by hand pauses the other", () => {
  const { app, terminal, scroll } = setup();
  scroll(1, 0.6);
  terminal.play();
  expect([app.playing, terminal.playing]).toEqual([false, true]);
  expect(scroll(0.95, 0.65)).toEqual([false, true]);
});

test("a video the visitor paused stays paused until they play it", () => {
  const { app, scroll } = setup();
  scroll(1, 0);
  app.stop();
  scroll(0, 1);
  expect(scroll(1, 0)).toEqual([false, false]);
  app.play();
  scroll(0, 0);
  expect(scroll(1, 0)).toEqual([true, false]);
});

test("dragging one video pauses the other", () => {
  const { spotlight, app, terminal, scroll } = setup();
  scroll(1, 0.6);
  spotlight.hold(terminal);
  expect(app.playing).toBe(false);
});

test("a video started by hand gives way once it leaves the screen", () => {
  const { terminal, scroll } = setup();
  scroll(1, 1);
  terminal.play();
  expect(scroll(1, 0.05)).toEqual([false, true]);
  expect(scroll(1, 0)).toEqual([true, false]);
});

test("a video resumes on return even beside a larger one the visitor paused", () => {
  const { app, terminal, scroll } = setup();
  scroll(1, 0.6);
  app.stop();
  terminal.play();
  expect(scroll(1, 0)).toEqual([false, false]);
  expect(scroll(1, 0.24)).toEqual([false, false]);
  expect(scroll(1, 0.25)).toEqual([false, true]);
  terminal.stop();
  scroll(1, 0);
  expect(scroll(1, 0.6)).toEqual([false, false]);
});

test("a video keeps playing when one the visitor paused becomes the larger", () => {
  const { app, scroll } = setup();
  scroll(1, 0);
  app.stop();
  expect(scroll(0.4, 0.8)).toEqual([false, true]);
  expect(scroll(0.8, 0.4)).toEqual([false, true]);
  expect(scroll(1, 0.05)).toEqual([false, true]);
  expect(scroll(1, 0)).toEqual([false, false]);
});

test("pausing one video does not start a larger one that is beside it", () => {
  const { app, scroll } = setup();
  scroll(0.5, 0.8);
  app.play();
  app.stop();
  expect(scroll(0.45, 0.85)).toEqual([false, false]);
});
