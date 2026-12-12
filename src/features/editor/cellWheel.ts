import type { TabId } from "../../ipc/bindings";
import { CELL_INSET, clamp, DOCK, restTop } from "./cellSizing";
import {
  atRest,
  carriesOn,
  contentScrolls,
  isNotch,
  NOTCH_MS,
  QUIET_MS,
  springStep,
  startsGesture,
  trackGesture,
  type Gesture,
  type Motion,
} from "./wheelGesture";

/** A frame longer than this moves the cells as if it had taken this long, so a slow render pauses them instead of skipping ahead. */
const MAX_FRAME_S = 0.032;
const LINE_PX = 16;
const STILL: Motion = { offset: 0, velocity: 0 };
/** A cell this close to its docked place counts as docked, so it docks as the cells settle rather than after. */
const DOCK_NEAR = 2;
/** The most edges drawn for the cells beyond a docked one. */
const MAX_EDGES = 2;

/** How many cells lie wholly out of sight above and below, to draw as edges behind the docked headings. */
export type Edges = { above: number; below: number };

export type WheelHost = {
  /** Makes a cell active. The notebook then calls `settle` with it. */
  go(id: TabId): void;
  reduced(): boolean;
  onEdges(edges: Edges): void;
};

/**
 * Keeps the active cell at rest between its docked neighbors, and turns the wheel into moves between cells.
 * The scroller has no scrolling of its own. This owns its `scrollTop`, which is always the active cell's resting place
 * plus `motion.offset`. `frame` surrounds the scroller, so the wheel also works over the cell rail.
 */
export class CellWheel {
  #at: TabId | null = null;
  #motion = STILL;
  #gesture: Gesture | null = null;
  #animation = 0;
  #quiet: ReturnType<typeof setTimeout> | undefined;
  #notch: ReturnType<typeof setTimeout> | undefined;
  #edges: Edges = { above: 0, below: 0 };

  constructor(
    private readonly scroller: HTMLElement,
    private readonly frame: HTMLElement,
    private readonly host: WheelHost,
  ) {
    // React's wheel listener is passive, and a turn between cells must not also scroll the rows under the pointer.
    frame.addEventListener("wheel", this.#onWheel, { passive: false });
    scroller.addEventListener("scroll", this.#onScroll, { passive: true });
  }

  destroy(): void {
    this.frame.removeEventListener("wheel", this.#onWheel);
    this.scroller.removeEventListener("scroll", this.#onScroll);
    cancelAnimationFrame(this.#animation);
    clearTimeout(this.#quiet);
    clearTimeout(this.#notch);
  }

  /** Brings a cell to rest. The first one is there at once, and the rest glide from where the notebook is. */
  settle(id: TabId): void {
    const first = this.#at === null;
    if (this.#at !== id) {
      this.#at = id;
      const away = this.scroller.scrollTop - this.#rest(id);
      const page = this.scroller.clientHeight;
      this.#motion = first || this.host.reduced() ? STILL : { ...this.#motion, offset: clamp(away, -page, page) };
    }
    this.layout();
    this.#animate();
  }

  /** Holds the active cell in place after cells change size, order, or number. */
  layout(): void {
    this.#place();
  }

  #cells(): HTMLElement[] {
    return [...this.scroller.querySelectorAll<HTMLElement>(".notebook-cell")];
  }

  #rest(id: TabId): number {
    const cells = this.#cells();
    const index = cells.findIndex((cell) => cell.dataset.cell === id);
    return index < 0 ? this.scroller.scrollTop : cells[index]!.offsetTop - restTop(index === 0);
  }

  #place(): void {
    if (this.#at !== null) {
      this.scroller.scrollTop = this.#rest(this.#at) + this.#motion.offset;
      if (this.#motion === STILL) delete this.scroller.dataset.moving;
      else this.scroller.dataset.moving = "";
    }
    this.#dock();
  }

  /**
   * Docks each cell by where it is now, not by which cell is active, so a heading changes as it reaches the edge.
   * A cell docks above once its heading, held at the top, hides the rest of it, and below once only its heading shows.
   */
  #dock(): void {
    const top = this.scroller.scrollTop;
    const page = this.scroller.clientHeight;
    const spans = this.#cells().map((cell) => ({ cell, top: cell.offsetTop - top, bottom: cell.offsetTop + cell.offsetHeight - top }));
    let above = 0;
    let below = 0;
    let shownBelow = false;
    for (const { cell, top: from, bottom } of spans) {
      // A cell with no height has not been laid out yet.
      const side = !cell.offsetHeight ? undefined : bottom <= DOCK + DOCK_NEAR ? "above" : from >= page - DOCK - DOCK_NEAR ? "below" : undefined;
      if (side && cell.dataset.docked !== side) cell.dataset.docked = side;
      else if (!side && cell.dataset.docked) delete cell.dataset.docked;
      if (!cell.offsetHeight) continue;
      if (bottom <= CELL_INSET) above++;
      if (from >= page - CELL_INSET) below++;
      else if (side === "below") shownBelow = true;
    }
    // The edges below stand behind a docked heading, so a cell that shows more than its heading has none.
    const edges = { above: Math.min(above, MAX_EDGES), below: shownBelow ? Math.min(below, MAX_EDGES) : 0 };
    if (edges.above === this.#edges.above && edges.below === this.#edges.below) return;
    this.#edges = edges;
    this.host.onEdges(edges);
  }

  #animate(): void {
    cancelAnimationFrame(this.#animation);
    if (this.#motion === STILL) return;
    let last = performance.now();
    const step = (now: number) => {
      const next = springStep(this.#motion, clamp((now - last) / 1000, 0, MAX_FRAME_S));
      last = now;
      this.#motion = atRest(next) ? STILL : next;
      this.#place();
      if (this.#motion !== STILL) this.#animation = requestAnimationFrame(step);
    };
    this.#animation = requestAnimationFrame(step);
  }

  #onScroll = (): void => {
    // Only the browser scrolls a notebook at rest, to show something that took focus. The cell it left glides back.
    if (this.#at === null || this.#motion !== STILL) return;
    const offset = this.scroller.scrollTop - this.#rest(this.#at);
    if (Math.abs(offset) <= 1) return;
    this.#motion = this.host.reduced() ? STILL : { offset, velocity: 0 };
    this.#place();
    this.#animate();
  };

  #neighbor(step: number): { id: TabId; distance: number } | null {
    const cells = this.#cells();
    const id = cells[cells.findIndex((cell) => cell.dataset.cell === this.#at) + step]?.dataset.cell;
    return this.#at !== null && id ? { id, distance: Math.abs(this.#rest(id) - this.#rest(this.#at)) } : null;
  }

  #onWheel = (e: WheelEvent): void => {
    if (e.defaultPrevented || e.ctrlKey || e.metaKey || Math.abs(e.deltaX) >= Math.abs(e.deltaY)) return;
    const delta = e.deltaY * (e.deltaMode === 1 ? LINE_PX : e.deltaMode === 2 ? this.scroller.clientHeight : 1);
    const last = this.#gesture;
    const fresh = startsGesture(last, delta, e.timeStamp);
    const owner = last && !fresh ? last.owner : contentScrolls(e.target as Element, this.frame, delta) ? "content" : "cells";
    const gesture = (this.#gesture = trackGesture(last, fresh, owner, delta, e.timeStamp));
    if (owner === "content") return;
    e.preventDefault();
    clearTimeout(this.#quiet);
    clearTimeout(this.#notch);
    if (owner === "spent") return;
    const neighbor = this.#neighbor(Math.sign(gesture.pull));
    // Past the first or last cell, cells pulled the other way earlier in the gesture still settle back.
    if (!neighbor) return void (this.#quiet = setTimeout(() => this.#animate(), QUIET_MS));
    if (carriesOn(gesture.pull, neighbor.distance)) return this.#carryOn(neighbor.id);
    if (isNotch(gesture)) {
      // Following a notch at once would jump the cells before they glide. If more events come, the next one makes up for it.
      this.#notch = setTimeout(() => this.#carryOn(neighbor.id), NOTCH_MS);
      return;
    }
    this.#quiet = setTimeout(() => this.#animate(), QUIET_MS);
    const held = last && !fresh && isNotch(last) ? last.pull : 0;
    if (!this.host.reduced()) this.#follow(delta, held, last && !fresh ? e.timeStamp - last.at : 0);
  };

  #follow(delta: number, held: number, elapsedMs: number): void {
    cancelAnimationFrame(this.#animation);
    const velocity = elapsedMs > 0 ? (delta / elapsedMs) * 1000 : 0;
    this.#motion = { offset: this.#motion.offset + delta + held, velocity };
    this.#place();
  }

  #carryOn(id: TabId): void {
    if (this.#gesture) this.#gesture = { ...this.#gesture, owner: "spent" };
    this.host.go(id);
  }
}
