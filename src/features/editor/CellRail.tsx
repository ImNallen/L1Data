import * as HoverCard from "@radix-ui/react-hover-card";
import { useState } from "react";
import type { TabId } from "../../ipc/bindings";
import { useLive } from "../../state/live";
import { runSummary } from "../../state/status";
import { useWorkspace } from "../../state/workspace";
import { goToCell } from "../notebooks/cellNavigation";
import { CellListRow, cellNumber } from "./CellListRow";
import { useStaleReason } from "./cellStatus";

function Tick({ id, index, active }: { id: TabId; index: number; active: boolean }) {
  const title = useWorkspace((s) => s.tabs[id]?.title ?? "");
  const failed = useLive((s) => {
    const run = s.consoles[id]?.run;
    return run?.kind === "Finished" && runSummary(run, undefined, 0)?.tone === "error";
  });
  const stale = useStaleReason(id) !== "";
  return (
    <button
      type="button"
      // The cells' titles and the keyboard already reach every cell, so the ticks stay out of the tab order.
      tabIndex={-1}
      data-testid={`cell-tick-${id}`}
      data-active={active}
      data-state={failed ? "failed" : stale ? "stale" : "ok"}
      aria-label={`Go to cell ${cellNumber(index)}, ${title}`}
      className="cell-tick"
      onMouseDown={(e) => e.preventDefault()}
      onClick={() => goToCell(id)}
    />
  );
}

/** One tick per cell at the notebook's right edge. Resting on it lists the cells. */
export function CellRail({ cells, active }: { cells: readonly TabId[]; active: TabId | null }) {
  const [open, setOpen] = useState(false);
  const [dragging, setDragging] = useState(false);
  if (cells.length < 2) return null;
  return (
    <HoverCard.Root open={open || dragging} onOpenChange={setOpen} openDelay={120} closeDelay={160}>
      <HoverCard.Trigger asChild>
        <nav data-testid="cell-rail" aria-label="Cells" className="cell-rail">
          {cells.map((id, index) => (
            <Tick key={id} id={id} index={index} active={id === active} />
          ))}
        </nav>
      </HoverCard.Trigger>
      <HoverCard.Portal>
        <HoverCard.Content data-testid="cell-list" side="left" align="center" sideOffset={4} collisionPadding={8} className="cell-list motion-pop">
          {cells.map((id, index) => (
            <CellListRow key={id} id={id} index={index} active={id === active} onDragging={setDragging} />
          ))}
        </HoverCard.Content>
      </HoverCard.Portal>
    </HoverCard.Root>
  );
}
