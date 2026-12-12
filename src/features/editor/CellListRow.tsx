import { useEffect, useEffectEvent, useRef, useState, type PointerEvent } from "react";
import { createPortal, flushSync } from "react-dom";
import type { TabId } from "../../ipc/bindings";
import { useLive } from "../../state/live";
import { useWorkspace } from "../../state/workspace";
import { cx } from "../../ui/primitives";
import { focusActiveCell, goToCell } from "../notebooks/cellNavigation";
import { clamp } from "./cellSizing";
import { RunStatus, useStaleReason } from "./cellStatus";

const START_PX = 4;
const EDGE_PX = 24;
const MAX_SCROLL_PX = 8;

type Press = { x: number; y: number; startY: number; list: HTMLElement; moved: boolean; from: number; to: number };
type Drop = { ghost: { top: number; left: number }; line: { top: number; left: number; width: number } | null };

export const cellNumber = (index: number) => String(index + 1).padStart(2, "0");

/**
 * Where a pointer at `y` drops the row at `from`: after every row whose middle is above it. `line` is the drop line's
 * viewport y halfway between the rows it falls between, or `null` when the cell would stay where it is.
 */
function dropAt(list: HTMLElement, y: number, from: number): { index: number; line: number | null } {
  const rects = [...list.querySelectorAll(".cell-list-row")].map((el) => el.getBoundingClientRect());
  const gap = rects.filter((r) => r.top + r.height / 2 < y).length;
  const index = gap > from ? gap - 1 : gap;
  const [first, second] = rects;
  if (index === from || !first) return { index, line: null };
  const half = second ? (second.top - first.bottom) / 2 : 0;
  const view = list.getBoundingClientRect();
  const line = gap === 0 ? first.top - half : rects[gap - 1]!.bottom + half;
  return { index, line: clamp(line, view.top + 1, view.bottom - 1) };
}

/** A cell in the rail's list. A click goes to the cell, and a drag moves it. */
export function CellListRow({ id, index, active, onDragging }: { id: TabId; index: number; active: boolean; onDragging: (dragging: boolean) => void }) {
  const title = useWorkspace((s) => s.tabs[id]?.title ?? "");
  const picked = useWorkspace((s) => s.activeResult[id]);
  const run = useLive((s) => s.consoles[id]?.run);
  const stale = useStaleReason(id);
  const press = useRef<Press | null>(null);
  const dragged = useRef(false);
  const [drop, setDrop] = useState<Drop | null>(null);
  const number = cellNumber(index);
  const dragging = drop !== null;

  const follow = () => {
    const p = press.current;
    if (!p) return;
    const { index: to, line } = dropAt(p.list, p.y, p.from);
    p.to = to;
    const { top, bottom, left, width } = p.list.getBoundingClientRect();
    setDrop({
      ghost: { top: clamp(p.y - 16, top, bottom - 32), left: p.x + 14 },
      line: line === null ? null : { top: line, left: left + 6, width: width - 12 },
    });
  };
  const end = () => {
    if (press.current?.moved) onDragging(false);
    press.current = null;
    setDrop(null);
  };
  const abandon = useEffectEvent(end);
  useEffect(() => {
    if (!dragging) return;
    let frame = requestAnimationFrame(function scroll() {
      const p = press.current;
      if (!p) return;
      const view = p.list.getBoundingClientRect();
      const into = Math.max(view.top + EDGE_PX - p.y, 0) - Math.max(p.y - (view.bottom - EDGE_PX), 0);
      if (into !== 0) {
        p.list.scrollTop -= Math.sign(into) * Math.min(Math.abs(into) / EDGE_PX, 1) * MAX_SCROLL_PX;
        follow();
      }
      frame = requestAnimationFrame(scroll);
    });
    const cancel = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      abandon();
    };
    const blur = () => abandon();
    window.addEventListener("keydown", cancel, true);
    window.addEventListener("blur", blur);
    return () => {
      cancelAnimationFrame(frame);
      window.removeEventListener("keydown", cancel, true);
      window.removeEventListener("blur", blur);
    };
  }, [dragging]);

  const onPointerDown = (e: PointerEvent<HTMLButtonElement>) => {
    const list = e.currentTarget.closest<HTMLElement>(".cell-list");
    dragged.current = false;
    if (e.button !== 0 || !list) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    press.current = { x: e.clientX, y: e.clientY, startY: e.clientY, list, moved: false, from: index, to: index };
  };
  const onPointerMove = (e: PointerEvent<HTMLButtonElement>) => {
    const p = press.current;
    if (!p) return;
    p.x = e.clientX;
    p.y = e.clientY;
    if (!p.moved && Math.abs(p.y - p.startY) < START_PX) return;
    if (!p.moved) onDragging(true);
    p.moved = true;
    dragged.current = true;
    follow();
  };
  const onPointerUp = () => {
    const p = press.current;
    end();
    if (!p?.moved || p.to === p.from) return;
    flushSync(() => useWorkspace.getState().moveCell(id, p.to));
    focusActiveCell();
  };
  return (
    <button
      type="button"
      data-testid={`cell-list-row-${id}`}
      data-active={active}
      data-dragging={dragging || undefined}
      aria-current={active || undefined}
      className={cx("cell-list-row", active && "bg-selected font-medium")}
      title={stale || undefined}
      // The press must leave focus in the notebook, where the cell it goes to takes it.
      onMouseDown={(e) => e.preventDefault()}
      onClick={() => {
        if (!dragged.current) goToCell(id);
      }}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={end}
      onLostPointerCapture={end}
    >
      <span className="font-mono text-ui-11 font-normal text-dim tabular-nums">{number}</span>
      <span className="min-w-0 flex-1 truncate">{title}</span>
      {stale && <span role="img" aria-label="Stale" className="size-1.5 shrink-0 rounded-full bg-amber" />}
      {run && <RunStatus testId={`cell-list-status-${id}`} run={run} picked={picked} className="max-w-[55%]" />}
      {drop &&
        createPortal(
          <>
            <div className="notebook-drag-ghost" style={drop.ghost}>
              <span className="font-mono text-ui-11 text-dim tabular-nums">{number}</span>
              <span className="min-w-0 truncate">{title}</span>
            </div>
            {drop.line && <div data-testid="cell-drop-line" className="notebook-drop-line" style={drop.line} />}
          </>,
          document.body,
        )}
    </button>
  );
}
