export type DraggedHeights = { editor: number | null; results: number | null };

/** Where a cell sits in its notebook. A cell leaves room for a docked neighbor on each side that has one. */
export type CellPlace = { first: boolean; last: boolean };

export type CellSizingInput = {
  viewport: number;
  place: CellPlace;
  lines: number;
  lineHeight: number;
  /** Height the Ask AI draft adds to the SQL. */
  preview: number;
  results: null | {
    table: boolean;
    rows: number | undefined;
    pageSize: number;
    rowHeight: number;
    chrome: number;
    pager: boolean;
    chart: boolean;
  };
  dragged: DraggedHeights;
};

export type CellHeights = {
  editor: number;
  results: number | null;
  editorMax: number;
  resultsMin: number;
  resultsMax: number;
};

const HEADING = 40;
const BORDERS = 2;
const HANDLE = 1;
const ADD_CELL = 24;
/** The gap above the first cell and below the last, which also holds the edges of cells beyond a docked one. */
export const CELL_INSET = 8;
/** A docked neighbor: the inset, then its heading and borders. */
export const DOCK = CELL_INSET + HEADING + BORDERS;
const GAP = HANDLE + ADD_CELL;
/** A cell that would leave its neighbor less than this below the heading takes the room instead, and the neighbor docks. */
const MIN_PEEK = 56;
export const EDITOR_MIN = 64;
const EDITOR_PADDING = 28;
const EDITOR_AUTO_SHARE = 0.4;
const FILTER_BAR = 38;
const PAGER = 36;
const READ_ONLY_NOTE = 26;
const TABLE_CONTROLS = FILTER_BAR + PAGER + READ_ONLY_NOTE;
const RESULTS_MIN = 80;
const RESULTS_MIN_QUERY = 128;
const RESULTS_MIN_TABLE = RESULTS_MIN_QUERY + TABLE_CONTROLS;
const QUERY_UNRUN_ROWS = 4;
const CHART_BODY = 260;

export const clamp = (px: number, min: number, max: number) => Math.min(max, Math.max(min, px));

/** Where the active cell's top rests in the notebook: below its docked neighbor, or at the inset when it is the first. */
export const restTop = (first: boolean) => (first ? CELL_INSET : DOCK + GAP);

/** Whether a neighbor with `visible` pixels of the notebook left for it shows as a docked heading. */
export const docksBelow = (visible: number) => visible < DOCK + MIN_PEEK;

const cellRoom = (viewport: number, { first, last }: CellPlace) => viewport - restTop(first) - GAP - (last ? CELL_INSET : DOCK);

/** A whole cell's height for `content`: the last cell fills the room, and any other takes at least half the notebook. */
export function cellHeight(viewport: number, place: CellPlace, content: number): number {
  const room = cellRoom(viewport, place);
  if (place.last || room - content < MIN_PEEK) return room;
  return Math.min(room, Math.max(content, Math.round(viewport / 2)));
}

export const bodyHeight = (viewport: number, place: CellPlace, content: number) => cellHeight(viewport, place, content + HEADING + BORDERS) - HEADING - BORDERS;

export function cellHeights({ viewport, place, lines, lineHeight, preview, results, dragged }: CellSizingInput): CellHeights {
  const room = bodyHeight(viewport, place, Infinity);
  const sql = lines * lineHeight + EDITOR_PADDING;
  if (!results) {
    const editorMax = Math.max(EDITOR_MIN, room);
    const editor = clamp(dragged.editor === null ? bodyHeight(viewport, place, sql + preview) : dragged.editor + preview, EDITOR_MIN, editorMax);
    return { editor, results: null, editorMax, resultsMin: 0, resultsMax: 0 };
  }
  const { table, rows, pageSize, rowHeight, chrome, pager, chart } = results;
  const split = room - HANDLE;
  const floor = clamp(split - EDITOR_MIN, RESULTS_MIN, table ? RESULTS_MIN_TABLE : RESULTS_MIN_QUERY);
  const editorMax = Math.max(EDITOR_MIN, split - floor);
  const editor = clamp((dragged.editor ?? Math.min(sql, Math.round(room * EDITOR_AUTO_SHARE))) + preview, EDITOR_MIN, editorMax);
  const fill = Math.max(floor, split - editor);
  const queryChrome = chrome + (pager ? PAGER : 0);
  // A table loads a page at a time, so before its rows arrive it holds a page's worth.
  const shownRows = Math.min(rows ?? (table ? pageSize : QUERY_UNRUN_ROWS), pageSize);
  const queryContent = chart ? queryChrome + CHART_BODY : queryChrome + shownRows * rowHeight;
  const content = table ? chrome + TABLE_CONTROLS + shownRows * rowHeight : queryContent;
  const auto = bodyHeight(viewport, place, editor + HANDLE + content) - editor - HANDLE;
  return { editor, results: clamp(dragged.results ?? auto, floor, fill), editorMax, resultsMin: floor, resultsMax: fill };
}
