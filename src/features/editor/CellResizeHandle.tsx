import { useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { handleLook } from "../../shell/ResizeHandle";
import { clamp } from "./cellSizing";

const STEP = 8;

type CellResizeHandleProps = {
  label: string;
  testId: string;
  value: number;
  min: number;
  max: number;
  lineColor: string;
  onResize(px: number | null): void;
};

export function CellResizeHandle({ label, testId, value, min, max, lineColor, onResize }: CellResizeHandleProps) {
  const [dragging, setDragging] = useState(false);
  const drag = useRef<{ y: number; from: number; moved: boolean } | null>(null);
  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    drag.current = { y: e.clientY, from: value, moved: false };
    setDragging(true);
  };
  const onPointerMove = (e: PointerEvent<HTMLDivElement>) => {
    if (!drag.current) return;
    if (!drag.current.moved && e.clientY === drag.current.y) return;
    drag.current.moved = true;
    onResize(clamp(drag.current.from + e.clientY - drag.current.y, min, max));
  };
  const onPointerEnd = () => {
    if (!drag.current) return;
    drag.current = null;
    setDragging(false);
  };
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const step = { ArrowUp: -STEP, ArrowDown: STEP }[e.key];
    if (step === undefined) return;
    e.preventDefault();
    onResize(clamp(value + step, min, max));
  };
  return (
    <div
      data-testid={testId}
      role="separator"
      aria-label={label}
      title={`${label}. Double-click to reset size.`}
      aria-description="Use arrow keys to resize. Double-click to reset size."
      aria-orientation="horizontal"
      aria-valuenow={value}
      aria-valuemin={min}
      aria-valuemax={max}
      tabIndex={0}
      data-separator={dragging ? "active" : undefined}
      className={`${handleLook("horizontal", lineColor)} cursor-ns-resize`}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerEnd}
      onPointerCancel={onPointerEnd}
      onKeyDown={onKeyDown}
      onDoubleClick={() => onResize(null)}
    />
  );
}
