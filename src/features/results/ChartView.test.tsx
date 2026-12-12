// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { commands, type ChartSeries, type ColumnMeta, type ConsoleState, type DrillPoint } from "../../ipc/bindings";
import type { RowResult } from "../../state/status";
import { activeId, allCells, shownNotebook, useWorkspace, type Tab } from "../../state/workspace";
import { dropEditor, textOf } from "../editor/editorStates";
import type { ChartSpec } from "./chart";
import { ChartView } from "./ChartView";
import { cellsState } from "../../testing/notebooks";

const columns: ColumnMeta[] = [
  { name: "region", type: { display: "text", category: "Text" }, source: null },
  { name: "revenue", type: { display: "numeric", category: "Numeric" }, source: null },
  { name: "orders", type: { display: "bigint", category: "Integer" }, source: null },
];

function result(rowCount: number, state: RowResult["state"] = "Complete"): RowResult {
  return {
    index: 0,
    plan: false,
    state,
    meta: {
      databaseKind: "Postgres",
      ref: { tabId: "t1", runId: 1, index: 0 },
      db: { connectionId: "c1", database: "shop" },
      columns,
      rowCount,
      rowsSeen: rowCount,
      truncated: null,
      elapsedMs: 5,
      allRows: { kind: "Statement" },
      repeatedRead: null,
    },
  };
}

const ok = (series: ChartSeries) => ({ status: "ok" as const, data: series });
const bars: ChartSpec = { kind: "Bar", x: 0, y: 1 };

beforeEach(() => {
  vi.spyOn(commands, "resultDrill").mockResolvedValue({ status: "error", error: { kind: "Ungrouped" } });
  vi.stubGlobal("PointerEvent", class extends MouseEvent {});
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(private readonly callback: ResizeObserverCallback) {}
      observe() {
        this.callback([{ contentRect: { width: 600, height: 300 } } as ResizeObserverEntry], this as unknown as ResizeObserver);
      }
      disconnect() {}
    },
  );
});

afterEach(() => {
  cleanup();
  for (const id of Object.keys(useWorkspace.getState().tabs)) dropEditor(id);
  useWorkspace.setState(useWorkspace.getInitialState(), true);
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("draws one bar per numeric value and names the chart", async () => {
  const series = vi.spyOn(commands, "resultSeries").mockResolvedValue(ok({ labels: ["north", "south", "east"], values: [120, null, 40.5], capped: false }));
  render(<ChartView result={result(3)} spec={bars} onSpec={() => {}} />);
  const plot = await screen.findByRole("img", { name: "Bar chart of revenue by region, 3 points" });
  expect(series).toHaveBeenCalledWith({ tabId: "t1", runId: 1, index: 0 }, 0, 1, 2000);
  expect(plot.querySelectorAll("path[fill='var(--color-run)']")).toHaveLength(2);
  expect(screen.getByTestId("chart-note").textContent).toBe("All 3 stored rows");
  expect(screen.getByText("north")).toBeTruthy();
});

it("says how many stored rows a capped series reads", async () => {
  vi.spyOn(commands, "resultSeries").mockResolvedValue(ok({ labels: ["1", "2"], values: [1, 2], capped: true }));
  render(<ChartView result={result(6915)} spec={{ kind: "Line", x: null, y: 1 }} onSpec={() => {}} />);
  await screen.findByRole("img", { name: "Line chart of revenue by row number, 2 points" });
  expect(screen.getByTestId("chart-note").textContent).toBe("First 2 of 6,915 stored rows");
});

it("shows the hovered bar's label and exact value", async () => {
  vi.spyOn(commands, "resultSeries").mockResolvedValue(ok({ labels: ["north", "south"], values: [1234.5678912, 10], capped: false }));
  render(<ChartView result={result(2)} spec={bars} onSpec={() => {}} />);
  const plot = await screen.findByRole("img");
  fireEvent.pointerMove(plot, { clientX: 100 });
  const tip = screen.getByTestId("chart-tooltip");
  expect(tip.textContent).toContain("1,234.5678912");
  expect(tip.textContent).toContain("revenue");
  expect(tip.textContent).toContain("north");
  fireEvent.pointerMove(plot, { clientX: 500 });
  expect(screen.getByTestId("chart-tooltip").textContent).toContain("south");
  fireEvent.pointerLeave(plot);
  expect(screen.queryByTestId("chart-tooltip")).toBeNull();
});

it("keeps the digits of a value too small for fixed decimals", async () => {
  vi.spyOn(commands, "resultSeries").mockResolvedValue(ok({ labels: ["a"], values: [0.0000001], capped: false }));
  render(<ChartView result={result(1)} spec={bars} onSpec={() => {}} />);
  fireEvent.pointerMove(await screen.findByRole("img"), { clientX: 300 });
  expect(screen.getByTestId("chart-tooltip").textContent).toContain("0.0000001");
});

it("says so when there are no rows", async () => {
  vi.spyOn(commands, "resultSeries").mockResolvedValue(ok({ labels: [], values: [], capped: false }));
  render(<ChartView result={result(0)} spec={bars} onSpec={() => {}} />);
  expect(await screen.findByText("No rows to chart.")).toBeTruthy();
});

it("offers the row number and every column as x, and only number columns as y", async () => {
  vi.spyOn(commands, "resultSeries").mockResolvedValue(ok({ labels: ["a"], values: [1], capped: false }));
  const onSpec = vi.fn();
  render(<ChartView result={result(1)} spec={bars} onSpec={onSpec} />);
  const user = userEvent.setup();
  await user.click(screen.getByTestId("chart-x"));
  expect(screen.getAllByRole("menuitem").map((m) => m.textContent)).toEqual(["Row number", "region", "revenue", "orders"]);
  await user.click(screen.getByTestId("chart-x-row"));
  expect(onSpec).toHaveBeenLastCalledWith({ kind: "Bar", x: null, y: 1 });
  await user.click(screen.getByTestId("chart-y"));
  expect(screen.getAllByRole("menuitem").map((m) => m.textContent)).toEqual(["revenue", "orders"]);
  await user.click(screen.getByTestId("chart-y-2"));
  expect(onSpec).toHaveBeenLastCalledWith({ kind: "Bar", x: 0, y: 2 });
});

it("keeps only the latest answer when the columns change mid-request", async () => {
  let answer: (series: ReturnType<typeof ok>) => void = () => {};
  vi.spyOn(commands, "resultSeries")
    .mockImplementationOnce(() => new Promise((resolve) => (answer = resolve)))
    .mockResolvedValueOnce(ok({ labels: ["by orders"], values: [7], capped: false }));
  const view = render(<ChartView result={result(1)} spec={bars} onSpec={() => {}} />);
  await waitFor(() => expect(commands.resultSeries).toHaveBeenCalledTimes(1));
  view.rerender(<ChartView result={result(1)} spec={{ ...bars, y: 2 }} onSpec={() => {}} />);
  await screen.findByText("by orders");
  await act(async () => answer(ok({ labels: ["stale"], values: [1], capped: false })));
  expect(screen.queryByText("stale")).toBeNull();
});

it("refetches at most every 300 ms while rows stream", async () => {
  vi.useFakeTimers();
  const series = vi.spyOn(commands, "resultSeries").mockResolvedValue(ok({ labels: ["a"], values: [1], capped: false }));
  const view = render(<ChartView result={result(1, "Streaming")} spec={bars} onSpec={() => {}} />);
  await act(async () => vi.advanceTimersByTimeAsync(0));
  expect(series).toHaveBeenCalledTimes(1);
  for (const rows of [2, 3, 4]) {
    view.rerender(<ChartView result={result(rows, "Streaming")} spec={bars} onSpec={() => {}} />);
    await act(async () => vi.advanceTimersByTimeAsync(50));
  }
  expect(series).toHaveBeenCalledTimes(1);
  await act(async () => vi.advanceTimersByTimeAsync(200));
  expect(series).toHaveBeenCalledTimes(2);
  view.rerender(<ChartView result={result(5)} spec={bars} onSpec={() => {}} />);
  await act(async () => vi.advanceTimersByTimeAsync(0));
  expect(series).toHaveBeenCalledTimes(3);
});

const db = { connectionId: "c1", database: "shop" };
const cell = (id: string, title: string): Tab => ({ id, title, console: { db, mode: "AutoCommit", schema: "sales" }, table: null });

function drillAnswers(sql: string, on = db) {
  return vi.spyOn(commands, "resultDrill").mockImplementation(async (_ref, point: DrillPoint) => ({
    status: "ok",
    data: { sql: point.kind === "Probe" ? "" : sql, db: on, schema: "reporting" },
  }));
}

function acceptRuns() {
  vi.spyOn(commands, "consoleConfigure").mockResolvedValue({ status: "ok", data: {} as ConsoleState });
  vi.spyOn(commands, "scriptParams").mockResolvedValue({ status: "ok", data: [] });
  return vi.spyOn(commands, "consoleRun").mockResolvedValue({ status: "ok", data: { runId: 1, statements: [], sources: [], usedParams: [] } });
}

it("opens the rows behind a clicked bar in a new cell after the chart's cell and runs it", async () => {
  useWorkspace.setState(cellsState([cell("t1", "Revenue"), cell("t2", "Later")]));
  vi.spyOn(commands, "resultSeries").mockResolvedValue(ok({ labels: ["north", "south"], values: [10, 4], capped: false }));
  const drill = drillAnswers("-- Rows behind south in Revenue\nSELECT * FROM orders WHERE (region) = 'south'");
  const run = acceptRuns();
  render(<ChartView result={result(2)} spec={bars} onSpec={() => {}} />);
  const plot = await screen.findByRole("img");
  await waitFor(() => expect(drill).toHaveBeenCalledWith({ tabId: "t1", runId: 1, index: 0 }, { kind: "Probe" }));
  fireEvent.pointerMove(plot, { clientX: 500 });
  expect((await screen.findByTestId("chart-drill-hint")).textContent).toBe("Click to open these rows");
  expect(plot.getAttribute("class")).toContain("cursor-pointer");

  fireEvent.click(plot, { clientX: 500 });
  await waitFor(() => expect(run).toHaveBeenCalled());
  expect(drill).toHaveBeenLastCalledWith({ tabId: "t1", runId: 1, index: 0 }, { kind: "Row", row: 1, title: "Revenue" });
  const order = allCells(useWorkspace.getState());
  expect(order).toHaveLength(3);
  const opened = order[1]!;
  expect([order[0], order[2]]).toEqual(["t1", "t2"]);
  expect(activeId(useWorkspace.getState())).toBe(opened);
  expect(useWorkspace.getState().tabs[opened]?.console).toEqual({ db, mode: "AutoCommit", schema: "reporting" });
  expect(textOf(opened)).toBe("-- Rows behind south in Revenue\nSELECT * FROM orders WHERE (region) = 'south'");
  expect(run).toHaveBeenCalledWith(
    opened,
    { kind: "script", text: textOf(opened), target: { kind: "all" }, mode: "Run", params: [], cells: expect.any(Array) },
    null,
  );
});

it("opens the rows of a result on another database in that database's notebook", async () => {
  useWorkspace.setState(cellsState([cell("t1", "Revenue"), cell("t2", "Later")]));
  vi.spyOn(commands, "resultSeries").mockResolvedValue(ok({ labels: ["north", "south"], values: [10, 4], capped: false }));
  const archive = { connectionId: "c1", database: "archive" };
  drillAnswers("SELECT 1", archive);
  const run = acceptRuns();
  render(<ChartView result={result(2)} spec={bars} onSpec={() => {}} />);
  fireEvent.click(await screen.findByRole("img"), { clientX: 500 });
  await waitFor(() => expect(run).toHaveBeenCalled());
  const notebook = shownNotebook(useWorkspace.getState());
  expect([notebook?.db, notebook?.cells.length]).toEqual([archive, 1]);
  expect(Object.values(useWorkspace.getState().notebooks).map((n) => n.cells.length)).toEqual([2, 1]);
});

it("opens the keyboard-focused point's rows on Enter", async () => {
  useWorkspace.setState(cellsState([cell("t1", "Revenue")]));
  vi.spyOn(commands, "resultSeries").mockResolvedValue(ok({ labels: ["north", "south"], values: [10, 4], capped: false }));
  const drill = drillAnswers("SELECT 1");
  const run = acceptRuns();
  render(<ChartView result={result(2)} spec={bars} onSpec={() => {}} />);
  const plot = await screen.findByRole("img");
  await waitFor(() => expect(drill).toHaveBeenCalledTimes(1));
  fireEvent.keyDown(plot, { key: "ArrowRight" });
  fireEvent.keyDown(plot, { key: "Enter" });
  await waitFor(() => expect(run).toHaveBeenCalled());
  expect(drill).toHaveBeenLastCalledWith({ tabId: "t1", runId: 1, index: 0 }, { kind: "Row", row: 0, title: "Revenue" });
});

it("explains a refused drill-down and opens nothing on a click", async () => {
  useWorkspace.setState(cellsState([cell("t1", "Revenue")]));
  vi.spyOn(commands, "resultSeries").mockResolvedValue(ok({ labels: ["north", "south"], values: [10, 4], capped: false }));
  const drill = vi
    .spyOn(commands, "resultDrill")
    .mockResolvedValue({ status: "error", error: { kind: "Unsupported", reason: "The chart's query uses UNION, INTERSECT, or EXCEPT." } });
  render(<ChartView result={result(2)} spec={bars} onSpec={() => {}} />);
  const plot = await screen.findByRole("img");
  await waitFor(() => expect(drill).toHaveBeenCalledTimes(1));
  fireEvent.pointerMove(plot, { clientX: 100 });
  expect((await screen.findByTestId("chart-drill-hint")).textContent).toBe("The chart's query uses UNION, INTERSECT, or EXCEPT.");
  expect(plot.getAttribute("class")).not.toContain("cursor-pointer");
  fireEvent.click(plot, { clientX: 100 });
  fireEvent.keyDown(plot, { key: "Enter" });
  await act(async () => {});
  expect(drill).toHaveBeenCalledTimes(1);
  expect(allCells(useWorkspace.getState())).toEqual(["t1"]);
});

it("says nothing about drill-down on a chart of ungrouped rows", async () => {
  vi.spyOn(commands, "resultSeries").mockResolvedValue(ok({ labels: ["north"], values: [10], capped: false }));
  render(<ChartView result={result(1)} spec={bars} onSpec={() => {}} />);
  const plot = await screen.findByRole("img");
  await waitFor(() => expect(commands.resultDrill).toHaveBeenCalledTimes(1));
  fireEvent.pointerMove(plot, { clientX: 300 });
  expect(screen.getByTestId("chart-tooltip")).toBeTruthy();
  expect(screen.queryByTestId("chart-drill-hint")).toBeNull();
});

it("filters a table tab to the clicked bar's whole x value without asking the engine to rewrite", async () => {
  vi.spyOn(commands, "resultSeries").mockResolvedValue(ok({ labels: ["north", "sou"], values: [10, 4], capped: false }));
  const full = vi.spyOn(commands, "resultCell").mockResolvedValue({ status: "ok", data: "south and beyond" });
  const onFilter = vi.fn();
  const view = render(<ChartView result={result(2)} spec={bars} onSpec={() => {}} onFilter={onFilter} />);
  const plot = await screen.findByRole("img");
  fireEvent.pointerMove(plot, { clientX: 500 });
  expect(screen.getByTestId("chart-drill-hint").textContent).toBe("Click to filter the table to this value");
  fireEvent.click(plot, { clientX: 500 });
  await waitFor(() => expect(onFilter).toHaveBeenCalledWith("region", "south and beyond"));
  expect(full).toHaveBeenCalledWith({ tabId: "t1", runId: 1, index: 0 }, 1, 0);
  expect(commands.resultDrill).not.toHaveBeenCalled();

  view.rerender(<ChartView result={result(2)} spec={{ ...bars, x: null }} onSpec={() => {}} onFilter={onFilter} />);
  fireEvent.pointerMove(await screen.findByRole("img"), { clientX: 500 });
  expect(screen.queryByTestId("chart-drill-hint")).toBeNull();
});

it("gives a refused point's own reason and still opens the others", async () => {
  useWorkspace.setState(cellsState([cell("t1", "Revenue")]));
  vi.spyOn(commands, "resultSeries").mockResolvedValue(ok({ labels: ["Ω", "a"], values: [10, 4], capped: false }));
  const reason = "A grouped varchar value is not plain ASCII, so its literal could spell another value in the column's code page.";
  const drill = vi
    .spyOn(commands, "resultDrill")
    .mockImplementation(async (_ref, point: DrillPoint) =>
      point.kind === "Row" && point.row === 0
        ? { status: "error", error: { kind: "Unsupported", reason } }
        : { status: "ok", data: { sql: point.kind === "Probe" ? "" : "SELECT 1", db, schema: null } },
    );
  const run = acceptRuns();
  render(<ChartView result={result(2)} spec={bars} onSpec={() => {}} />);
  const plot = await screen.findByRole("img");
  await waitFor(() => expect(drill).toHaveBeenCalledWith({ tabId: "t1", runId: 1, index: 0 }, { kind: "Probe" }));
  fireEvent.pointerMove(plot, { clientX: 100 });
  expect(screen.queryByTestId("chart-drill-hint")).toBeNull();
  await waitFor(() => expect(screen.getByTestId("chart-drill-hint").textContent).toBe(reason));
  expect(plot.getAttribute("class")).not.toContain("cursor-pointer");
  fireEvent.click(plot, { clientX: 100 });
  await act(async () => {});
  expect(run).not.toHaveBeenCalled();

  fireEvent.pointerMove(plot, { clientX: 500 });
  await waitFor(() => expect(screen.getByTestId("chart-drill-hint").textContent).toBe("Click to open these rows"));
  expect(plot.getAttribute("class")).toContain("cursor-pointer");
  fireEvent.click(plot, { clientX: 500 });
  await waitFor(() => expect(run).toHaveBeenCalled());
  expect(drill).toHaveBeenLastCalledWith({ tabId: "t1", runId: 1, index: 0 }, { kind: "Row", row: 1, title: "Revenue" });
});
