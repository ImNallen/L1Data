import type { ColumnMeta, ColSpan, RowSpan } from "../../ipc/bindings";
import type { RowView } from "../../state/rowCache";
import type { CellValue, TableEdits } from "../../state/tableEdits";
import { useWorkspace } from "../../state/workspace";
import type { Cell } from "./GridRows";
import { groupCount, toTsv } from "./format";

const COPY_ROW_LIMIT = 50_000;

export type Selection = { anchor: Cell; focus: Cell } | null;

const STEPS: Record<string, [number, number]> = {
  ArrowUp: [-1, 0],
  ArrowDown: [1, 0],
  ArrowLeft: [0, -1],
  ArrowRight: [0, 1],
  PageUp: [-20, 0],
  PageDown: [20, 0],
};

export function nextFocus(key: string, mod: boolean, from: Cell, rowCount: number, colCount: number): Cell | null {
  const lastRow = rowCount - 1;
  const lastCol = colCount - 1;
  if (key === "Home") return { row: mod ? 0 : from.row, col: 0 };
  if (key === "End") return { row: mod ? lastRow : from.row, col: lastCol };
  if (mod && key.startsWith("Arrow")) {
    const edges: Record<string, Cell> = {
      ArrowUp: { row: 0, col: from.col },
      ArrowDown: { row: lastRow, col: from.col },
      ArrowLeft: { row: from.row, col: 0 },
      ArrowRight: { row: from.row, col: lastCol },
    };
    return edges[key] ?? null;
  }
  const step = STEPS[key];
  if (!step) return null;
  const [dr, dc] = step;
  return {
    row: Math.max(0, Math.min(lastRow, from.row + dr)),
    col: Math.max(0, Math.min(lastCol, from.col + dc)),
  };
}

export function selectRows(anchorRow: number, focusRow: number, colCount: number): NonNullable<Selection> {
  const firstCol = 0;
  const lastCol = colCount - 1;
  return { anchor: { row: anchorRow, col: lastCol }, focus: { row: focusRow, col: firstCol } };
}

export function fullRowRange(sel: Selection, colCount: number): [number, number] | null {
  if (!sel || Math.min(sel.anchor.col, sel.focus.col) !== 0 || Math.max(sel.anchor.col, sel.focus.col) !== colCount - 1) return null;
  return [Math.min(sel.anchor.row, sel.focus.row), Math.max(sel.anchor.row, sel.focus.row)];
}

export function selectionBounds(sel: NonNullable<Selection>) {
  return {
    r0: Math.min(sel.anchor.row, sel.focus.row),
    r1: Math.max(sel.anchor.row, sel.focus.row),
    c0: Math.min(sel.anchor.col, sel.focus.col),
    c1: Math.max(sel.anchor.col, sel.focus.col),
  };
}

export function visualCellCount(sel: NonNullable<Selection>): number {
  const { r0, r1, c0, c1 } = selectionBounds(sel);
  return (r1 - r0 + 1) * (c1 - c0 + 1);
}

export function storedSpan(sel: NonNullable<Selection>, rowCount: number): { rows: RowSpan; cols: ColSpan } | null {
  const { r0, r1, c0, c1 } = selectionBounds(sel);
  if (rowCount === 0 || r0 >= rowCount) return null;
  return { rows: { start: r0, end: Math.min(r1, rowCount - 1) }, cols: { start: c0, end: c1 } };
}

export function selectionTouchesPending(
  sel: NonNullable<Selection>,
  rowCount: number,
  columns: ColumnMeta[],
  edits: TableEdits,
  cache: RowView,
  keyOf: (row: number) => string | null,
): boolean {
  const { r0, r1, c0, c1 } = selectionBounds(sel);
  const names = columns.slice(c0, c1 + 1).map((column) => column.name);
  const unseen = Object.keys(edits.updates).length > 0 || Object.keys(edits.deletes).length > 0;
  for (let row = r0; row <= r1; row++) {
    if (row >= rowCount) return true;
    if (!cache.get(row)) {
      if (unseen) return true;
      continue;
    }
    const key = keyOf(row);
    if (!key) {
      if (unseen) return true;
      continue;
    }
    if (key in edits.deletes) return true;
    const values = edits.updates[key]?.values;
    if (values && names.some((name) => name in values)) return true;
  }
  return false;
}

export function inSelection(sel: Selection, row: number, col: number): boolean {
  if (!sel) return false;
  const r0 = Math.min(sel.anchor.row, sel.focus.row);
  const r1 = Math.max(sel.anchor.row, sel.focus.row);
  const c0 = Math.min(sel.anchor.col, sel.focus.col);
  const c1 = Math.max(sel.anchor.col, sel.focus.col);
  return row >= r0 && row <= r1 && col >= c0 && col <= c1;
}

/** `pending(row, col)` is the value a pending edit or new row shows there, or undefined for the stored value. */
export async function copySelection(
  cache: RowView,
  sel: NonNullable<Selection>,
  rowCount: number,
  total: number,
  pending: (row: number, col: number) => CellValue | undefined,
) {
  const notify = useWorkspace.getState().notify;
  const r0 = Math.min(sel.anchor.row, sel.focus.row);
  const r1 = Math.min(Math.max(sel.anchor.row, sel.focus.row), total - 1);
  const c0 = Math.min(sel.anchor.col, sel.focus.col);
  const c1 = Math.max(sel.anchor.col, sel.focus.col);
  if (r1 - r0 + 1 > COPY_ROW_LIMIT) {
    notify(`Copy is limited to ${groupCount(COPY_ROW_LIMIT)} rows. Use Export for the full result.`);
    return;
  }
  if (r0 < rowCount) await cache.ensure({ start: r0, end: Math.min(r1, rowCount - 1) + 1 }, rowCount);
  const rows: (string | null)[][] = [];
  for (let r = r0; r <= r1; r++) {
    const row = cache.get(r);
    const out: (string | null)[] = [];
    for (let c = c0; c <= c1; c++) {
      const shown = pending(r, c);
      if (shown !== undefined) out.push(shown);
      else if (r >= rowCount) out.push(null);
      else out.push(cache.isCut(r, c) ? ((await cache.loadFull(r, c)) ?? null) : (row?.[c] ?? null));
    }
    rows.push(out);
  }
  await navigator.clipboard.writeText(toTsv(rows));
  const cells = (r1 - r0 + 1) * (c1 - c0 + 1);
  if (cells > 1) notify(`Copied ${groupCount(cells)} cells.`);
}
