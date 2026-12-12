import * as Menu from "@radix-ui/react-dropdown-menu";
import {
  ChartColumnIcon,
  CheckIcon,
  ChevronDownIcon,
  ChevronFirstIcon,
  ChevronLastIcon,
  ChevronLeftIcon,
  ChevronRightIcon,
  CircleAlertIcon,
  LockIcon,
  MinusIcon,
  PlusIcon,
  SquareTerminalIcon,
  Table2Icon,
  Undo2Icon,
} from "lucide-react";
import { useEffect, useId, useMemo, useRef, useState, useSyncExternalStore, type RefObject } from "react";
import type { ColumnMeta, ConsoleState, QueryError, RunState, TabId } from "../../ipc/bindings";
import { useLive, type OutputLog } from "../../state/live";
import {
  isBusy,
  outputTone,
  refKey,
  resultView,
  rowResults,
  runStatements,
  runSummary,
  shownResult,
  type ResultDisplay,
  type ResultView,
  type Summary,
} from "../../state/status";
import { useCatalog, viewFor } from "../../state/catalog";
import { databaseKindFor } from "../../state/databaseKind";
import { loadEditSupport, useEditSupport } from "../../state/editSupport";
import { applyErrorText, editRefusalText } from "../../ipc/errors";
import { NO_EDITS, pendingCount, useTableEdits } from "../../state/tableEdits";
import { isFiltered, isTableTab, tabTarget, useWorkspace, type ResultDisplayPref, type Tab, type TableTab } from "../../state/workspace";
import { Button, cx, IconButton, MenuContent, MenuItem, Spinner } from "../../ui/primitives";
import { MAC } from "../../shell/hostedWindow";
import { useNow } from "../../ui/useNow";
import {
  dropChangedRows,
  isBrowsing,
  lastTablePage,
  loadTableOnce,
  onEditorDocChanged,
  revertEdits,
  saveSettings,
  setTablePage,
  submitEdits,
  updateTableQuery,
} from "../editor/runActions";
import { defaultChart, restoreChart, type ChartSpec } from "./chart";
import { editTarget, readOnlyReasonText, withRowCheck, type EditTarget } from "./editTarget";
import { ChartView } from "./ChartView";
import { ExportMenu } from "./ExportMenu";
import { FilterBar } from "./FilterBar";
import { groupCount, hasResultPager, PAGE_SIZES, pageStatus, pluralRows, resultPage, type RowWindow } from "./format";
import { ErrorBlock, OutputPanel } from "./OutputPanel";
import { PlanView } from "./PlanView";
import { gridEditing, ResultGrid, type GridActions, type GridEditing, type GridQuery } from "./ResultGrid";
import { acceptSelectionTotals, type SelectionSlot } from "./selectionTotals";
import { cycleTableOrder, filterForValue, useFilterDrafts, useTableOrder } from "./tableQuery";

const NO_OUTPUT: OutputLog = { entries: [], dropped: 0 };
const IDLE: RunState = { kind: "Idle" };
const NO_COLUMNS: ColumnMeta[] = [];

function PagerBar({
  testId,
  pageTestId,
  page,
  label,
  isLast,
  lastDisabled,
  onPage,
  onLast,
}: {
  testId: string;
  pageTestId: string;
  page: number;
  label: string;
  isLast: boolean;
  lastDisabled: boolean;
  onPage: (page: number) => void;
  onLast: () => void;
}) {
  const size = useWorkspace((s) => s.settings.tablePageSize);
  return (
    <div data-testid={testId} className="flex h-9 shrink-0 items-center justify-center gap-0.5 border-t border-grid bg-bg px-2 text-ui-12.5 text-muted">
      <IconButton aria-label="First page" disabled={page === 0} onClick={() => onPage(0)}>
        <ChevronFirstIcon size={15} />
      </IconButton>
      <IconButton aria-label="Previous page" disabled={page === 0} onClick={() => onPage(page - 1)}>
        <ChevronLeftIcon size={15} />
      </IconButton>
      <Menu.Root modal={false}>
        <Menu.Trigger
          data-testid={pageTestId}
          className="inline-flex h-7 items-center gap-1 rounded-md pr-1.5 pl-2 whitespace-nowrap text-fg tabular-nums hover:bg-hover data-[state=open]:bg-hover"
        >
          {label}
          {/* The name keeps the visible range first, so a voice command that says what it sees still finds it. */}
          <span className="sr-only">, rows per page</span>
          <ChevronDownIcon size={13} className="text-muted" />
        </Menu.Trigger>
        <MenuContent align="end">
          {PAGE_SIZES.map((n) => (
            <MenuItem key={n} testId={`page-size-${n}`} checked={n === size} onSelect={() => void saveSettings({ tablePageSize: n })}>
              {groupCount(n)} per page
            </MenuItem>
          ))}
        </MenuContent>
      </Menu.Root>
      <IconButton aria-label="Next page" disabled={isLast} onClick={() => onPage(page + 1)}>
        <ChevronRightIcon size={15} />
      </IconButton>
      <IconButton aria-label="Last page" disabled={lastDisabled} onClick={onLast}>
        <ChevronLastIcon size={15} />
      </IconButton>
    </div>
  );
}

export function useRowEstimate(tab: Tab | undefined): number | null {
  const browse = tab?.table;
  return useCatalog((s) => {
    if (!browse) return null;
    const schema = viewFor(s.views, tab?.console.db)?.catalog.schemas.find((sc) => sc.name === browse.schema);
    return schema?.relations.find((r) => r.name === browse.table)?.rowEstimate ?? null;
  });
}

function TablePager({ tab, rows }: { tab: TableTab; rows: number }) {
  const size = useWorkspace((s) => s.settings.tablePageSize);
  const busy = useLive((s) => isBusy(s.consoles[tab.id]));
  const { page, query, exactRowCount } = tab.table;
  const estimate = useRowEstimate(tab);
  const { label, isLast } = pageStatus(page, size, rows, isFiltered(query) ? null : estimate, exactRowCount);
  return (
    <PagerBar
      testId="table-pager"
      pageTestId="table-page"
      page={page}
      label={label}
      isLast={isLast}
      lastDisabled={isLast || busy}
      onPage={(next) => setTablePage(tab.id, next)}
      onLast={() => void lastTablePage(tab.id)}
    />
  );
}

function SummaryText({ summary }: { summary: Summary }) {
  return (
    <span
      data-testid="result-status"
      data-tone={summary.tone}
      className={cx("flex min-w-0 items-center gap-1.5 text-ui-13", summary.tone === "error" ? "text-danger" : "text-dim")}
    >
      {summary.tone === "ok" && <CheckIcon size={15} className="shrink-0 text-green" />}
      {summary.tone === "error" && <CircleAlertIcon size={14} className="shrink-0" />}
      {summary.tone === "running" && <Spinner />}
      <span title={summary.text} className="line-clamp-2 [overflow-wrap:anywhere]">
        {summary.text}
      </span>
    </span>
  );
}

/**
 * Says the settled summary to a screen reader. It stays empty while the run ticks, so the clock is not read out and
 * a repeat run with the same summary is heard again. The pane keys it by tab, so switching tabs reads nothing.
 */
function RunAnnouncement({ summary }: { summary: Summary | null }) {
  const text = !summary || summary.tone === "running" ? "" : summary.tone === "error" ? `Query failed: ${summary.text}` : summary.text;
  return (
    <span data-testid="run-announcement" role="status" className="sr-only">
      {text}
    </span>
  );
}

function CursorPosition() {
  const { line, col } = useWorkspace((s) => s.cursor);
  return (
    <span data-testid="cursor-position" className="text-ui-12.5 whitespace-nowrap text-dim tabular-nums">
      Ln {line}, Col {col}
    </span>
  );
}

function ExportStatus({ progress }: { progress: NonNullable<ConsoleState["export"]> }) {
  return (
    <span data-testid="export-status" role="status" className="flex min-w-0 items-center gap-1.5 text-ui-13 text-dim">
      <Spinner />
      <span className="line-clamp-2 tabular-nums [overflow-wrap:anywhere]">Exporting {pluralRows(progress.rows)}…</span>
    </span>
  );
}

function ErrorPanel({ error }: { error: QueryError }) {
  return (
    <div className="selectable flex-1 overflow-auto bg-bg px-5 py-4 text-ui-13 leading-6">
      <ErrorBlock error={error} />
    </div>
  );
}

function ReadOnlyLabel({ reason }: { reason: string }) {
  const id = useId();
  return (
    <>
      <span
        data-testid="read-only"
        tabIndex={0}
        title={reason}
        aria-describedby={id}
        className="inline-flex h-6 shrink-0 items-center gap-1 rounded-[4px] px-1.5 text-ui-12 whitespace-nowrap text-dim outline-none hover:text-muted focus-visible:ring-1 focus-visible:ring-focus"
      >
        <LockIcon size={12} />
        Read-only
      </span>
      <span id={id} hidden>
        {reason}
      </span>
    </>
  );
}

function Empty({ children }: { children: React.ReactNode }) {
  return <div className="grid flex-1 place-items-center bg-bg text-ui-13 text-dim">{children}</div>;
}

function EditBar({
  tabId,
  editable,
  canSubmit,
  deleteRefusal,
  actions,
}: {
  tabId: TabId | null;
  editable: boolean;
  canSubmit: boolean;
  deleteRefusal: string | undefined;
  actions: RefObject<GridActions | null>;
}) {
  const edits = useTableEdits((s) => (tabId ? s.byTab[tabId] : undefined) ?? NO_EDITS);
  const pending = pendingCount(edits);
  const changed = Object.keys(edits.stale ?? {}).length;
  const busy = useTableEdits((s) => (tabId ? s.submitting[tabId] === true : false));
  if (!editable && pending === 0) return null;
  return (
    <div data-testid="edit-bar" className="flex max-w-full flex-wrap items-center gap-0.5">
      <Button
        data-testid="add-row"
        aria-label="Add row"
        title="Add row"
        className="h-7! rounded-[4px]! bg-bg px-2!"
        disabled={!editable}
        onClick={() => actions.current?.addRow()}
      >
        <PlusIcon size={14} />
        Add row
      </Button>
      <Button
        data-testid="delete-rows"
        variant="ghost"
        className="h-7! rounded-[4px]! px-2!"
        aria-label="Delete selected rows"
        title={deleteRefusal ?? "Delete or restore the selected rows (⌘⌫)"}
        disabled={!editable || deleteRefusal !== undefined}
        onClick={() => actions.current?.deleteSelectedRows()}
      >
        <MinusIcon size={14} />
        Delete
      </Button>
      {pending > 0 && (
        <>
          <div className="mx-1.5 h-4 w-px bg-control" />
          <span
            data-testid="pending-count"
            className="mr-1.5 rounded-[4px] border border-amber/10 bg-amber/10 px-1.5 py-0.5 text-ui-12.5 whitespace-nowrap text-amber tabular-nums"
          >
            {pending} pending
          </span>
          {changed > 0 && (
            <Button
              data-testid="drop-changed-rows"
              variant="ghost"
              className="h-7! rounded-[4px]! px-2!"
              title="Discard the staged edits of the rows another session changed, and reload the page"
              disabled={busy}
              onClick={() => tabId && void dropChangedRows(tabId)}
            >
              {changed === 1 ? "Drop changed row" : `Drop ${changed} changed rows`}
            </Button>
          )}
          <Button
            data-testid="revert-edits"
            variant="ghost"
            className="h-7! rounded-[4px]! px-2!"
            title="Discard the staged changes"
            disabled={busy}
            onClick={() => tabId && void revertEdits(tabId)}
          >
            <Undo2Icon size={14} />
            Revert
          </Button>
          <Button
            data-testid="submit-edits"
            variant="primary"
            className="h-7! rounded-[4px]! px-2.5!"
            title="Send the staged changes (⌘S)"
            disabled={!canSubmit || busy}
            onClick={() => tabId && void submitEdits(tabId)}
          >
            <CheckIcon size={14} />
            Submit
          </Button>
        </>
      )}
    </div>
  );
}

function Segment({ testId, pressed, onClick, children }: { testId: string; pressed: boolean; onClick: () => void; children: React.ReactNode }) {
  return (
    <button
      type="button"
      data-testid={testId}
      aria-pressed={pressed}
      onClick={onClick}
      className={cx("inline-flex h-6 items-center gap-1 rounded-[4px] px-2 text-ui-12 transition-colors", pressed ? "bg-bg text-fg" : "text-dim hover:text-fg")}
    >
      {children}
    </button>
  );
}

function failedError(run: RunState): QueryError | undefined {
  if (run.kind !== "Finished") return undefined;
  const failed = run.statements.find((s) => s.status.kind === "Failed");
  return failed?.status.kind === "Failed" ? failed.status.error : undefined;
}

function RunTail({ run }: { run: RunState }) {
  if (run.kind === "Idle")
    return (
      <div className="px-4 text-center">
        <p className="text-ui-13.5 text-muted">Results appear here</p>
        <p className="mt-1">Run a statement with {MAC ? "⌘↵" : "Ctrl+Enter"}.</p>
      </div>
    );
  if (run.kind === "Running") {
    return (
      <span className="flex items-center gap-2">
        <Spinner /> Running
      </span>
    );
  }
  const error = failedError(run);
  if (error) return <ErrorBlock error={error} />;
  if (run.outcome === "Cancelled") return "Cancelled.";
  const commands = runStatements(run).flatMap((s) => s.outputs.flatMap((o) => (o.kind === "Command" ? [o.tag] : [])));
  if (commands.length) return commands.join(", ");
  return rowResults(run).length ? null : "The statement returned no rows.";
}

function ResultBody({
  run,
  view,
  output,
  query,
  target,
  editing,
  actions,
  onSelectionTotals,
  rowWindow,
  onFindOutsideWindow,
  chart,
  onChart,
}: {
  run: RunState;
  view: ResultView;
  output: OutputLog;
  query: GridQuery | null;
  target: EditTarget;
  editing: GridEditing | null;
  actions: RefObject<GridActions | null>;
  onSelectionTotals: (slot: SelectionSlot) => void;
  rowWindow: RowWindow | null;
  onFindOutsideWindow: (row: number) => void;
  chart: ChartSpec | null;
  onChart: (spec: ChartSpec) => void;
}) {
  switch (view.kind) {
    case "rows":
      return (
        <ResultGrid
          key={`${view.result.meta.ref.runId}:${view.result.index}`}
          meta={view.result.meta}
          done={view.result.state !== "Streaming"}
          query={query}
          target={target}
          editing={editing}
          actionsRef={actions}
          onSelectionTotals={onSelectionTotals}
          rowWindow={rowWindow}
          onFindOutsideWindow={onFindOutsideWindow}
        />
      );
    case "plan":
      return <PlanView result={view.result} />;
    case "chart":
      return chart ? (
        <ChartView
          result={view.result}
          spec={chart}
          onSpec={onChart}
          onFilter={query ? (column, value) => query.onFilterValue(column, value, false) : undefined}
        />
      ) : (
        <Empty>No number column to chart.</Empty>
      );
    case "output":
      return <OutputPanel log={output} />;
    case "tail": {
      const error = failedError(run);
      if (error) return <ErrorPanel error={error} />;
      return (
        <Empty>
          <RunTail run={run} />
        </Empty>
      );
    }
    default: {
      const unreachable: never = view;
      return unreachable;
    }
  }
}

export function ResultsPane({ tabId }: { tabId: TabId | null }) {
  const tab = useWorkspace((s) => (tabId ? s.tabs[tabId] : undefined));
  const picked = useWorkspace((s) => (tabId ? s.activeResult[tabId] : undefined));
  const databaseKind = useWorkspace((s) => databaseKindFor(tab?.console.db ?? null, s.configs));
  const setActiveResult = useWorkspace((s) => s.setActiveResult);
  const console = useLive((s) => (tabId ? s.consoles[tabId] : undefined));
  const run = console?.run ?? IDLE;
  const busy = isBusy(console);
  const now = useNow(run.kind === "Running", 100);
  const results = rowResults(run);
  const shown = shownResult(run, picked);
  const summary = runSummary(run, picked, now);
  const output = useLive((s) => (tabId ? s.output[tabId] : undefined)) ?? NO_OUTPUT;
  const shownRef = shown ? refKey(shown.meta.ref) : "";
  const storedPref = useWorkspace((s) => (tabId ? s.resultDisplay[tabId]?.[shownRef] : undefined));
  const columns = shown && !shown.plan ? shown.meta.columns : undefined;
  const saved = tab?.charts?.find((c) => c.index === shown?.index);
  const restored = !storedPref && columns && saved ? restoreChart(columns, saved) : null;
  const pref: ResultDisplayPref = storedPref ?? { key: shownRef, display: restored && saved?.visible ? "chart" : "default", chart: restored };
  const chartDefault = columns ? defaultChart(columns) : null;
  const setDisplayPref = (next: ResultDisplayPref) => {
    if (!tabId || !shown) return;
    const spec = next.chart ?? chartDefault;
    const chart =
      columns && spec && (next.display === "chart" || next.chart)
        ? {
            index: shown.index,
            kind: spec.kind,
            x: spec.x === null ? null : columns[spec.x]!.name,
            y: columns[spec.y]!.name,
            visible: next.display === "chart",
          }
        : undefined;
    useWorkspace.getState().setResultDisplay(tabId, { ...next, chart: spec }, chart);
  };
  const view = resultView(run, picked, output.entries.length > 0, pref.display);
  const showDisplay = (next: ResultDisplay) => {
    setDisplayPref({ ...pref, display: next });
    if (view.kind === "output" && tabId && shown) setActiveResult(tabId, shown.index);
  };
  const tone = outputTone(output.entries);
  const outputPick = run.kind === "Idle" ? undefined : { kind: "output" as const, runId: run.runId, result: shown?.index };

  const isTable = isTableTab(tab);
  const browsingNow = () => tab !== undefined && isBrowsing(tab);
  const browsing = useSyncExternalStore(onEditorDocChanged, browsingNow, browsingNow);
  const browsingTable = browsing && isTableTab(tab) ? tab : null;
  const pager = browsingTable && view.kind === "rows" ? browsingTable : null;
  const addDraft = useFilterDrafts((s) => s.add);
  const sort = useTableOrder(browsingTable);
  const gridQuery: GridQuery | null = browsingTable && {
    sort,
    filtered: new Set(browsingTable.table.query.filters.map((f) => f.column)),
    onSort: (column, additive) => void cycleTableOrder(browsingTable, column, additive),
    onFilterColumn: (column) => addDraft(browsingTable.id, column),
    onFilterValue: (column, value, negate) =>
      updateTableQuery(browsingTable.id, (q) => ({ ...q, filters: [...q.filters, filterForValue(column, value, negate)] })),
  };
  useEffect(() => {
    if (tabId && isTable) loadTableOnce(tabId);
  }, [tabId, isTable]);
  const tabDb = tabTarget(tab);
  const catalogView = useCatalog((s) => viewFor(s.views, tabDb));
  const staged = useTableEdits((s) => (tabId ? s.byTab[tabId] : undefined));
  const found = useMemo(() => editTarget({ run, view: catalogView, db: tabDb, edits: staged }), [run, catalogView, tabDb, staged]);
  const targetTable = found.kind === "Table" ? found.table : null;
  // Asked again for each result the tab shows, which also comes after the tab's session exists.
  const supportKey =
    targetTable && databaseKind === "SqlServer" && catalogView && shown
      ? JSON.stringify([targetTable.db, targetTable.schema, targetTable.table, catalogView.catalog.version, shown.meta.ref.runId])
      : null;
  const supportEntry = useEditSupport((s) => (tabId ? s.byTab[tabId] : undefined));
  const support = supportKey !== null && supportEntry?.key === supportKey ? supportEntry : null;
  useEffect(() => {
    if (tabId && targetTable && supportKey !== null && !busy && supportEntry?.key !== supportKey)
      void loadEditSupport(tabId, targetTable.schema, targetTable.table, supportKey);
  }, [tabId, targetTable, supportKey, busy, supportEntry?.key]);
  const shownColumns = shown?.meta.columns ?? NO_COLUMNS;
  const target = useMemo(() => withRowCheck(found, support?.support ?? null, shownColumns), [found, support?.support, shownColumns]);
  const editing = useMemo(() => gridEditing(target, support?.support ?? null), [target, support?.support]);
  const refusal =
    browsingTable && target.kind === "ReadOnly" && target.reason.kind === "View"
      ? "Views are read-only here. Use a SQL script to change their rows."
      : support?.support?.kind === "Refused"
        ? `Edits are unavailable here: ${editRefusalText(support.support.reason)}. Use a SQL script to change these rows.`
        : support?.error
          ? `L1 Data could not check this table for edits. ${applyErrorText(support.error)}`
          : null;
  const readOnly = view.kind === "rows" && !busy && !refusal && target.kind === "ReadOnly" ? readOnlyReasonText(target.reason) : null;
  const actions = useRef<GridActions | null>(null);
  const shownKeyRef = useRef(shownRef);
  // oxlint-disable-next-line react/refs -- the selection totals callback reads the newest shown key, and nothing renders from this ref
  shownKeyRef.current = shownRef;
  const [totals, setTotals] = useState<SelectionSlot | null>(null);
  if (view.kind !== "rows" || (totals !== null && totals.key !== shownRef)) {
    if (totals !== null) setTotals(null);
  }
  const onSelectionTotals = (next: SelectionSlot) => {
    setTotals((current) => acceptSelectionTotals(current, next, shownKeyRef.current));
  };
  const selectionText = view.kind === "rows" && totals?.key === shownRef ? totals.text : null;
  const pageSize = useWorkspace((s) => s.settings.tablePageSize);
  const [pageAnchor, setPageAnchor] = useState<{ key: string; row: number } | null>(null);
  if ((pageAnchor?.key ?? "") !== shownRef) setPageAnchor({ key: shownRef, row: 0 });
  const anchorRow = pageAnchor?.key === shownRef ? pageAnchor.row : 0;
  const showRow = (row: number) => setPageAnchor({ key: shownRef, row });
  const rowsPerPage = Math.max(1, pageSize);
  const queryPage =
    view.kind === "rows" && !browsingTable && hasResultPager(view.result.meta.rowCount)
      ? resultPage(view.result.meta.rowCount, rowsPerPage, Math.floor(anchorRow / rowsPerPage))
      : null;
  const exporting = console?.export ?? null;
  const importing = console?.import ?? null;

  return (
    <section className="flex h-full min-h-0 flex-col bg-bg">
      <div className="flex min-h-10 shrink-0 flex-wrap items-center gap-x-3 gap-y-1.5 border-b border-grid bg-canvas py-1.5 pr-2 pl-2.5">
        <EditBar
          tabId={tabId}
          editable={!busy && editing !== null && tabId !== null}
          canSubmit={!busy && editing !== null}
          deleteRefusal={editing?.deleteRefusal}
          actions={actions}
        />
        {readOnly && <ReadOnlyLabel reason={readOnly} />}
        {results.length > 1 && (
          <div data-testid="result-selector" className="flex max-w-full items-center gap-0.5 overflow-x-auto rounded-md border border-control p-0.5">
            {results.map((r, i) => (
              <button
                key={r.index}
                type="button"
                data-testid={`result-pick-${r.index}`}
                title={`Result ${i + 1} · ${pluralRows(r.meta.rowCount)}`}
                onClick={() => tabId && setActiveResult(tabId, r.index)}
                className={cx(
                  "h-5 min-w-6 shrink-0 rounded px-1.5 font-mono text-ui-11.5",
                  "result" in view && view.result.index === r.index ? "bg-pill text-fg" : "text-dim hover:text-muted",
                )}
              >
                {i + 1}
              </button>
            ))}
          </div>
        )}

        <div className="flex min-w-0 flex-[1_1_12rem] flex-wrap items-center justify-end gap-x-3 gap-y-1">
          {importing ? (
            <span data-testid="import-status" role="status" className="flex min-w-0 items-center gap-1.5 text-ui-13 text-dim">
              <Spinner />
              <span className="line-clamp-2 tabular-nums [overflow-wrap:anywhere]">
                {importing.finishing
                  ? "Finishing import…"
                  : `Importing ${importing.rows.toLocaleString()} / ${importing.totalRows.toLocaleString()} rows · ${importing.bytes.toLocaleString()} / ${importing.totalBytes.toLocaleString()} bytes`}
              </span>
            </span>
          ) : exporting ? (
            <ExportStatus progress={exporting} />
          ) : (
            summary && <SummaryText summary={summary} />
          )}
          {selectionText !== null && (
            <span data-testid="result-selection" title={selectionText} className="line-clamp-2 min-w-0 text-ui-13 text-dim [overflow-wrap:anywhere]">
              {selectionText}
            </span>
          )}
        </div>
        <RunAnnouncement key={tabId} summary={summary} />

        <div className="ml-auto flex max-w-full flex-wrap items-center gap-2">
          {tab && <CursorPosition />}
          <div className="flex items-center gap-0.5">
            {shown?.plan && (
              <Button
                data-testid="plan-rows-toggle"
                className="h-7! rounded-[4px]! px-2!"
                onClick={() => setDisplayPref({ ...pref, display: pref.display === "rows" ? "default" : "rows" })}
              >
                {pref.display === "rows" ? "Plan" : "Rows"}
              </Button>
            )}
            {chartDefault && (
              <div role="group" aria-label="Result view" className="mr-1 flex h-7 items-center rounded-[4px] border border-control p-px">
                <Segment testId="view-rows" pressed={view.kind === "rows"} onClick={() => showDisplay("rows")}>
                  <Table2Icon size={12} />
                  Rows
                </Segment>
                <Segment testId="view-chart" pressed={view.kind === "chart"} onClick={() => showDisplay("chart")}>
                  <ChartColumnIcon size={12} />
                  Chart
                </Segment>
              </div>
            )}
            <ExportMenu
              tab={tab}
              result={shown}
              table={
                browsingTable && {
                  page: browsingTable.table.page,
                  pageSize,
                  exactRowCount: browsingTable.table.exactRowCount ?? null,
                  filtered: isFiltered(browsingTable.table.query),
                }
              }
              disabled={!shown || busy}
            />
            <IconButton
              data-testid="output-toggle"
              data-tone={tone}
              aria-label="Output"
              title="Output"
              aria-pressed={view.kind === "output"}
              disabled={output.entries.length === 0 || !tabId}
              onClick={() => {
                const pick = view.kind === "output" ? (shown?.index ?? 0) : outputPick;
                if (tabId && pick !== undefined) setActiveResult(tabId, pick);
              }}
              className={cx("rounded-[4px]!", view.kind === "output" && "bg-pill!", tone === "warn" ? "text-amber!" : view.kind === "output" && "text-fg!")}
            >
              <SquareTerminalIcon size={16} />
            </IconButton>
          </div>
        </div>
      </div>

      {refusal && (
        <p data-testid="edit-refusal" className="border-b border-grid px-3 py-1 text-ui-11.5 text-dim">
          {refusal}
        </p>
      )}
      {exporting?.writeError && (
        <p data-testid="export-write-error" className="border-b border-grid px-3 py-1 text-ui-11.5 text-amber">
          Couldn't write the file: {exporting.writeError}. The query keeps reading to the end so the session survives. Esc stops it now and resets the session.
        </p>
      )}
      {browsingTable && <FilterBar tab={browsingTable} />}

      <div className="relative flex min-h-0 flex-1 flex-col">
        <ResultBody
          run={run}
          view={view}
          output={output}
          query={gridQuery}
          target={target}
          editing={editing}
          actions={actions}
          onSelectionTotals={onSelectionTotals}
          rowWindow={queryPage?.window ?? null}
          onFindOutsideWindow={showRow}
          chart={pref.chart ?? chartDefault}
          onChart={(spec) => setDisplayPref({ ...pref, chart: spec })}
        />
      </div>
      {pager && <TablePager tab={pager} rows={shown?.meta.rowsSeen ?? 0} />}
      {queryPage && (
        <PagerBar
          testId="result-pager"
          pageTestId="result-page"
          page={queryPage.page}
          label={queryPage.label}
          isLast={queryPage.isLast}
          lastDisabled={queryPage.isLast}
          onPage={(page) => showRow(page * rowsPerPage)}
          onLast={() => showRow(queryPage.lastPage * rowsPerPage)}
        />
      )}
    </section>
  );
}
