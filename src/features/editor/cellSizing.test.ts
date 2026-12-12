import { expect, it } from "vitest";
import { bodyHeight, cellHeight, cellHeights, docksBelow, restTop, type CellPlace, type CellSizingInput } from "./cellSizing";

const VIEWPORT = 900;
const CHROME = 80;
const ROW = 24;
const PAGER = 36;
const TABLE_CONTROLS = 100;
const SQL = 5 * 20 + 28;

const FIRST = { first: true, last: false };
const MIDDLE = { first: false, last: false };
const LAST = { first: false, last: true };
const ONLY = { first: true, last: true };

const room = (place: CellPlace, viewport = VIEWPORT) => bodyHeight(viewport, place, Infinity);

function heights(overrides: Partial<CellSizingInput>) {
  return cellHeights({
    viewport: VIEWPORT,
    place: MIDDLE,
    lines: 5,
    lineHeight: 20,
    preview: 0,
    results: null,
    dragged: { editor: null, results: null },
    ...overrides,
  });
}
const table = (rows?: number, pageSize = 1000) => ({ table: true, rows, pageSize, rowHeight: ROW, chrome: CHROME, pager: false, chart: false });
const query = (rows?: number, pager = false, chart = false, pageSize = 1000) => ({
  table: false,
  rows,
  pageSize,
  rowHeight: ROW,
  chrome: CHROME,
  pager,
  chart,
});
const body = ({ editor, results }: ReturnType<typeof cellHeights>) => editor + (results === null ? 0 : results + 1);

it("leaves a full cell the notebook less a docked heading for each neighbor", () => {
  expect([ONLY, FIRST, MIDDLE, LAST].map((place) => cellHeight(VIEWPORT, place, 5000))).toEqual([
    900 - 8 - 25 - 8,
    900 - 8 - 25 - 50,
    900 - 75 - 25 - 50,
    900 - 75 - 25 - 8,
  ]);
  expect([restTop(true), restTop(false)]).toEqual([8, 75]);
});

it("gives the last cell the whole room, and any other at least half the notebook, whatever it holds", () => {
  expect([ONLY, LAST].map((place) => cellHeight(VIEWPORT, place, 100))).toEqual([ONLY, LAST].map((place) => cellHeight(VIEWPORT, place, 5000)));
  expect([FIRST, MIDDLE].map((place) => cellHeight(VIEWPORT, place, 100))).toEqual([450, 450]);
  expect(cellHeight(VIEWPORT, MIDDLE, 600)).toBe(600);
});

it("never stops between showing a neighbor and docking it", () => {
  for (let content = 0; content < 1200; content++) {
    const height = cellHeight(VIEWPORT, MIDDLE, content);
    const visible = VIEWPORT - restTop(false) - height - 25;
    expect(docksBelow(visible) ? visible : 50, `content ${content}`).toBe(50);
  }
});

it("fills the cell with its SQL and results", () => {
  for (const place of [ONLY, FIRST, MIDDLE, LAST]) {
    expect(body(heights({ place, results: query(1000) }))).toBe(room(place));
    expect(body(heights({ place, results: table(1000) }))).toBe(room(place));
  }
  expect(body(heights({ place: LAST, results: query(1) }))).toBe(room(LAST));
  expect(body(heights({ place: LAST }))).toBe(room(LAST));
});

it("sizes a table for one page while its rows load", () => {
  const ten = CHROME + TABLE_CONTROLS + 10 * ROW;
  expect(heights({ results: table(undefined, 10) }).results).toBe(ten);
  expect(heights({ results: table(10, 10) }).results).toBe(ten);
});

it("shows at most a page of a query's rows, and its pager", () => {
  expect(heights({ results: query(200, true, false, 10) }).results).toBe(CHROME + PAGER + 10 * ROW);
});

it("gives a charted result the chart's height whatever its row count", () => {
  expect(heights({ results: query(6, false, true) }).results).toBe(heights({ results: query(1000, false, true) }).results);
});

it("caps an automatic editor at 40% of the room, and a dragged one at what the results leave", () => {
  expect(heights({ lines: 100, results: query(1000) }).editor).toBe(Math.round(room(MIDDLE) * 0.4));
  expect(heights({ results: table(1000), dragged: { editor: 2000, results: null } })).toMatchObject({ editor: room(MIDDLE) - 1 - 228, results: 228 });
});

it("gives automatic results less room when the editor is dragged taller", () => {
  expect(heights({ results: table(1000), dragged: { editor: 400, results: null } })).toMatchObject({ editor: 400, results: room(MIDDLE) - 1 - 400 });
});

it("keeps a dragged result inside a shrinking notebook and restores it when the notebook grows", () => {
  const dragged = { editor: null, results: 500 };
  expect(heights({ results: table(1000), dragged }).results).toBe(500);
  expect(body(heights({ viewport: 600, results: table(1000), dragged }))).toBe(room(MIDDLE, 600));
  expect(heights({ results: table(1000), dragged }).results).toBe(500);
});

it("never drops results under their floor", () => {
  expect(heights({ results: table(1000), dragged: { editor: null, results: 50 } }).results).toBe(228);
  expect(heights({ results: query(1000), dragged: { editor: null, results: 50 } }).results).toBe(128);
});

it("adds an Ask AI draft's height to the SQL, automatic or dragged", () => {
  expect(heights({ results: query(1000), preview: 60 }).editor).toBe(SQL + 60);
  expect(heights({ results: query(1000), preview: 60, dragged: { editor: 200, results: null } }).editor).toBe(260);
});

it("holds the minimum sizes before the first measure", () => {
  expect(heights({ viewport: 0, results: table(1000) })).toMatchObject({ editor: 64, results: 80 });
});
