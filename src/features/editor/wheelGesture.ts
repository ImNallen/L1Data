/** Quiet this long between wheel events ends a gesture. */
export const QUIET_MS = 150;
/** A lone event this long before the next is one notch of a mouse wheel, since a trackpad reports every few milliseconds. */
export const NOTCH_MS = 50;
/** The slowest notch WebKit and Chromium report on macOS is just over 4 px. A finger's first event is smaller. */
const NOTCH_MIN_PX = 4;
/** How many events in a row must run slower than half the gesture's peak before a faster one counts as a new flick. */
const DECAY_EVENTS = 4;

/**
 * What a gesture moves, decided when it starts: the SQL or rows under the pointer, or the cells. A gesture moves at most
 * one cell, so it is `spent` once it has, and its leftover momentum moves nothing.
 */
export type GestureOwner = "content" | "cells" | "spent";

export type Gesture = {
  owner: GestureOwner;
  at: number;
  /** How far the gesture has scrolled, signed. */
  pull: number;
  events: number;
  direction: number;
  peak: number;
  /** The slowest event since the peak, and how many in a row ran slower than half of it. */
  low: number;
  slow: number;
};

/** macOS sends momentum as more wheel events, so a flick made while the last one still coasts shows only as a jump in speed. */
export function startsGesture(last: Gesture | null, delta: number, at: number): boolean {
  if (!last || at - last.at > QUIET_MS) return true;
  const size = Math.abs(delta);
  if (Math.sign(delta) !== last.direction) return size > 2;
  return last.slow >= DECAY_EVENTS && size > last.low * 2 + 8;
}

export function trackGesture(last: Gesture | null, fresh: boolean, owner: GestureOwner, delta: number, at: number): Gesture {
  const size = Math.abs(delta);
  if (!last || fresh) return { owner, at, pull: delta, events: 1, direction: Math.sign(delta), peak: size, low: size, slow: 0 };
  const peak = Math.max(last.peak, size);
  const slow = size < peak / 2 ? last.slow + 1 : 0;
  return { ...last, at, pull: last.pull + delta, events: last.events + 1, peak, slow, low: slow === 0 ? size : Math.min(last.low, size) };
}

export const isNotch = (gesture: Gesture) => gesture.events === 1 && gesture.peak >= NOTCH_MIN_PX;

/** Cells carry on to the next one once a gesture has pulled them a quarter of the way there. */
export const carriesOn = (pull: number, distance: number) => Math.abs(pull) >= distance / 4;

/** Whether anything from `target` up to `root` can still scroll the way `delta` points. */
export function contentScrolls(target: Element | null, root: Element, delta: number): boolean {
  for (let el = target; el && el !== root; el = el.parentElement) {
    const room = el.scrollHeight - el.clientHeight;
    if (room <= 1 || !/auto|scroll/.test(getComputedStyle(el).overflowY)) continue;
    if (delta < 0 ? el.scrollTop > 1 : room - el.scrollTop > 1) return true;
  }
  return false;
}

/** Per second. The cells cover most of their way in about a quarter of a second. */
const STIFFNESS = 20;

export type Motion = { offset: number; velocity: number };

/** One step of a spring that pulls `offset` to 0 and never swings past it. */
export function springStep({ offset, velocity }: Motion, seconds: number): Motion {
  const fastest = Math.abs(offset) * STIFFNESS;
  const v = offset > 0 ? Math.max(velocity, -fastest) : Math.min(velocity, fastest);
  const pull = v + STIFFNESS * offset;
  const decay = Math.exp(-STIFFNESS * seconds);
  return { offset: (offset + pull * seconds) * decay, velocity: (v - STIFFNESS * pull * seconds) * decay };
}

export const atRest = ({ offset, velocity }: Motion) => Math.abs(offset) < 0.5 && Math.abs(velocity) < 30;
