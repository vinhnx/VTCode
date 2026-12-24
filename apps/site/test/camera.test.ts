import { expect, test } from "bun:test";
import { cameraAt } from "../src/camera";

test("holds the close-up through the opening and rests flat afterwards", () => {
  expect(cameraAt(0, 2000, true)).toMatchObject({ near: 1, pitch: 38, roll: -14, opacity: 1 });
  expect(cameraAt(2000, 2000, true).near).toBe(1);
  expect(cameraAt(2001, 2000, true).near).toBeLessThan(1);
  expect(cameraAt(5000, 2000, true)).toMatchObject({ zoom: 1, near: 0 });
  expect(Math.abs(cameraAt(90_000, 2000, true).roll)).toBe(0);
});

test("the pull back never reverses", () => {
  let last = Infinity;
  for (let at = 2000; at <= 5000; at += 50) {
    const { zoom } = cameraAt(at, 2000, true);
    expect(zoom).toBeLessThanOrEqual(last);
    last = zoom;
  }
});

test("with reduced motion the view only changes while it is invisible", () => {
  const frames = Array.from({ length: 6000 }, (_, at) => cameraAt(at, 2000, false));
  const cuts = frames.flatMap(({ zoom, opacity }, at) => (at > 0 && zoom !== frames[at - 1]!.zoom ? [opacity] : []));
  expect(cuts).toEqual([0]);
  expect(frames[0]).toMatchObject({ near: 1, opacity: 1 });
  expect(frames.at(-1)).toMatchObject({ zoom: 1, near: 0, opacity: 1 });
});
