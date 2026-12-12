// @vitest-environment jsdom
import { expect, it, vi } from "vitest";
import { atRest, contentScrolls, isNotch, springStep, startsGesture, trackGesture, type Gesture, type Motion } from "./wheelGesture";

/** Plays wheel events `ms` apart, and returns how many gestures they made. */
function gestures(deltas: number[], ms = 8): { count: number; last: Gesture } {
  let last: Gesture | null = null;
  let count = 0;
  deltas.forEach((delta, i) => {
    const fresh = startsGesture(last, delta, i * ms);
    if (fresh) count++;
    last = trackGesture(last, fresh, "cells", delta, i * ms);
  });
  return { count, last: last! };
}

const flick = [2, 8, 20, 40, 60, 55, 50, 44, 38, 33, 28, 24, 20, 17, 14, 12, 10, 8, 7, 6, 5, 4, 3, 2, 2, 1, 1];

it("takes a flick and its momentum as one gesture", () => {
  const { count, last } = gestures(flick);
  expect(count).toBe(1);
  expect(last.pull).toBe(flick.reduce((a, b) => a + b));
});

it("takes a second flick made while the first still coasts as a new gesture", () => {
  expect(gestures([...flick.slice(0, 20), ...flick.slice(2)]).count).toBe(2);
});

it("starts over after a pause or a turn back, but not on a finger's wobble", () => {
  expect(gestures([10, 10, 10], 200).count).toBe(3);
  expect(gestures([10, 10, -10, -10]).count).toBe(2);
  expect(gestures([10, 10, -1, 10]).count).toBe(1);
});

it("tells a mouse wheel's notch from a finger's first event", () => {
  expect([isNotch(gestures([100]).last), isNotch(gestures([4.2]).last), isNotch(gestures([1]).last), isNotch(gestures([100, 100]).last)]).toEqual([
    true,
    true,
    false,
    false,
  ]);
});

it("scrolls what is under the pointer until it reaches its end", () => {
  const root = document.createElement("div");
  root.innerHTML = `<div style="overflow-y: auto"><span></span></div>`;
  const rows = root.firstElementChild as HTMLElement;
  vi.spyOn(rows, "scrollHeight", "get").mockReturnValue(500);
  vi.spyOn(rows, "clientHeight", "get").mockReturnValue(200);
  const at = (top: number) => {
    rows.scrollTop = top;
    return [contentScrolls(rows.firstElementChild, root, -1), contentScrolls(rows.firstElementChild, root, 1)];
  };
  document.body.append(root);
  expect([at(0), at(150), at(300)]).toEqual([
    [false, true],
    [true, true],
    [true, false],
  ]);
  root.remove();
});

it("brings the cells to rest without swinging past", () => {
  for (const velocity of [-40_000, 0, 4000]) {
    let motion: Motion = { offset: 500, velocity };
    let frames = 0;
    while (!atRest(motion) && frames < 200) {
      motion = springStep(motion, 1 / 60);
      expect(motion.offset).toBeGreaterThanOrEqual(0);
      frames++;
    }
    expect(frames).toBeLessThan(60);
  }
});
