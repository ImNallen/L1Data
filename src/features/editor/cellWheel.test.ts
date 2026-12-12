// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { CellWheel, type Edges } from "./cellWheel";

const PAGE = 900;
const HEIGHT = 700;
const STEP = HEIGHT + 25;

let frame: HTMLElement;
let scroller: HTMLElement;
let wheel: CellWheel;
let reduced: boolean;
let went: string[];
let edges: Edges;

const cell = (id: string) => scroller.querySelector<HTMLElement>(`[data-cell="${id}"]`)!;
const docked = () => ["a", "b", "c"].map((id) => cell(id).dataset.docked);
const rest = (index: number) => (index === 0 ? 0 : 8 + index * STEP - 75);
const turn = (deltaY: number, init: WheelEventInit = {}, target: Element = cell("a")) => {
  const event = new WheelEvent("wheel", { deltaY, bubbles: true, cancelable: true, ...init });
  target.dispatchEvent(event);
  return event;
};
/** A finger on a trackpad: events every 8 ms, each too small to be a mouse notch at first. */
const swipe = (...deltas: number[]) =>
  deltas.forEach((delta) => {
    turn(delta);
    vi.advanceTimersByTime(8);
  });

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "requestAnimationFrame", "cancelAnimationFrame", "performance", "Date"] });
  // jsdom stamps events with the real clock.
  vi.spyOn(Event.prototype, "timeStamp", "get").mockImplementation(() => performance.now());
  vi.advanceTimersByTime(1000);
  reduced = false;
  went = [];
  frame = document.createElement("div");
  frame.innerHTML = `<div>${["a", "b", "c"].map((id) => `<section class="notebook-cell" data-cell="${id}"></section>`).join("")}</div>`;
  scroller = frame.firstElementChild as HTMLElement;
  document.body.append(frame);
  vi.spyOn(scroller, "clientHeight", "get").mockReturnValue(PAGE);
  [...scroller.children].forEach((el, i) => {
    vi.spyOn(el as HTMLElement, "offsetTop", "get").mockReturnValue(8 + i * STEP);
    vi.spyOn(el as HTMLElement, "offsetHeight", "get").mockReturnValue(HEIGHT);
  });
  edges = { above: 0, below: 0 };
  wheel = new CellWheel(scroller, frame, {
    go: (id) => {
      went.push(id);
      wheel.settle(id);
    },
    reduced: () => reduced,
    onEdges: (next) => (edges = next),
  });
  wheel.settle("a");
});

afterEach(() => {
  wheel.destroy();
  frame.remove();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it("starts at rest, with the cells out of sight docked", () => {
  expect([scroller.scrollTop, docked()]).toEqual([0, [undefined, undefined, "below"]]);
});

it("docks a cell by where it is as the cells move, not by which one is active", () => {
  wheel.settle("b");
  expect(docked()).toEqual([undefined, undefined, "below"]);
  vi.advanceTimersByTime(100);
  // Part way there, the second cell is active but the first still shows more than its heading.
  expect([scroller.scrollTop > 0 && scroller.scrollTop < rest(1), docked()[0]]).toEqual([true, undefined]);
  vi.advanceTimersByTime(1000);
  // The first cell's heading now hides the rest of it, and more than a heading of the third shows.
  expect([scroller.scrollTop, docked(), scroller.dataset.moving]).toEqual([rest(1), ["above", undefined, undefined], undefined]);
});

it("counts the cells wholly out of sight beyond a docked heading", () => {
  wheel.settle("c");
  vi.advanceTimersByTime(1000);
  expect([docked(), edges]).toEqual([["above", "above", undefined], { above: 1, below: 0 }]);
});

it("glides to another cell, and arrives at once with reduced motion", () => {
  wheel.settle("b");
  expect(scroller.scrollTop).toBe(0);
  vi.advanceTimersByTime(100);
  expect(scroller.scrollTop).toBeGreaterThan(0);
  expect(scroller.scrollTop).toBeLessThan(rest(1));
  expect(scroller.dataset.moving).toBe("");
  vi.advanceTimersByTime(1000);
  expect(scroller.scrollTop).toBe(rest(1));

  reduced = true;
  wheel.settle("c");
  expect([scroller.scrollTop, scroller.dataset.moving]).toEqual([rest(2), undefined]);
});

it("follows a short swipe and springs back", () => {
  swipe(2, 10, 20, 20);
  expect(scroller.scrollTop).toBe(52);
  vi.advanceTimersByTime(1500);
  expect([scroller.scrollTop, went]).toEqual([0, []]);
});

it("springs back when a swipe turns back past the first cell", () => {
  swipe(2, 10, -10, -10, -10);
  vi.advanceTimersByTime(1500);
  expect([scroller.scrollTop, scroller.dataset.moving, went]).toEqual([0, undefined, []]);
});

it("moves one cell for a swipe, however long its momentum runs", () => {
  swipe(2, 10, ...Array.from({ length: 20 }, () => 40), ...Array.from({ length: 30 }, (_, i) => 39 - i));
  expect(went).toEqual(["b"]);
  vi.advanceTimersByTime(1500);
  expect(scroller.scrollTop).toBe(rest(1));
  swipe(2, 10, ...Array.from({ length: 20 }, () => 40));
  expect(went).toEqual(["b", "c"]);
});

it("moves one cell for a mouse wheel's notch, without a jump before the glide", () => {
  turn(100);
  vi.advanceTimersByTime(40);
  expect([scroller.scrollTop, went]).toEqual([0, []]);
  vi.advanceTimersByTime(20);
  expect(went).toEqual(["b"]);
  vi.advanceTimersByTime(1000);
  turn(-100);
  vi.advanceTimersByTime(1000);
  expect([went, scroller.scrollTop]).toEqual([["b", "a"], 0]);
});

it("catches up when a fast swipe's first event looked like a notch", () => {
  swipe(10, 10, 10);
  expect(scroller.scrollTop).toBe(30);
});

it("stays put past the first and last cells", () => {
  const event = turn(-100);
  vi.advanceTimersByTime(1000);
  expect([scroller.scrollTop, went, event.defaultPrevented]).toEqual([0, [], true]);
});

it("lets rows scroll to their end before a new swipe moves the cells", () => {
  const rows = document.createElement("div");
  rows.style.overflowY = "auto";
  cell("a").append(rows);
  vi.spyOn(rows, "scrollHeight", "get").mockReturnValue(2000);
  vi.spyOn(rows, "clientHeight", "get").mockReturnValue(400);
  expect(turn(100, {}, rows).defaultPrevented).toBe(false);
  rows.scrollTop = 1600;
  vi.advanceTimersByTime(20);
  expect(turn(100, {}, rows).defaultPrevented).toBe(false);
  vi.advanceTimersByTime(1000);
  expect(went).toEqual([]);
  turn(100, {}, rows);
  vi.advanceTimersByTime(100);
  expect(went).toEqual(["b"]);
});

it("leaves zooming and sideways scrolling alone", () => {
  for (const init of [{ ctrlKey: true }, { metaKey: true }, { deltaX: 200 }]) expect(turn(100, init).defaultPrevented).toBe(false);
  vi.advanceTimersByTime(1000);
  expect(went).toEqual([]);
});

it("glides back when the browser scrolls a notebook at rest", () => {
  scroller.scrollTop = 120;
  scroller.dispatchEvent(new Event("scroll"));
  vi.advanceTimersByTime(1000);
  expect(scroller.scrollTop).toBe(0);
});
