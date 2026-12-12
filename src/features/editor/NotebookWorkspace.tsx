import { DENSITY_FACTOR, gridRowHeight } from "../../shell/appearance";
import { StartCommands } from "../../shell/StartCommands";
import { EditorView } from "@codemirror/view";
import { ChevronDownIcon, CopyPlusIcon, ListIndentIncreaseIcon, Maximize2Icon, NetworkIcon, PlayIcon, RefreshCwIcon, SquareIcon, XIcon } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type MouseEvent, type ReactNode, type RefObject } from "react";
import { flushSync } from "react-dom";
import type { TabId } from "../../ipc/bindings";
import { useLive } from "../../state/live";
import { canCancel, hasUncommittedWork, isBusy, refKey, rowResults, shownResult } from "../../state/status";
import { activeId, isFiltered, isMapCell, shownNotebook, useWorkspace } from "../../state/workspace";
import { cx, IconButton } from "../../ui/primitives";
import { hasResultPager, pageRows } from "../results/format";
import { ResultsPane, useRowEstimate } from "../results/ResultsPane";
import { AddCellMenu } from "./AddCellMenu";
import { cellNumber } from "./CellListRow";
import { CellRail } from "./CellRail";
import { CellResizeHandle } from "./CellResizeHandle";
import { bodyHeight, cellHeights, clamp, EDITOR_MIN, type CellPlace, type DraggedHeights } from "./cellSizing";
import { RunStatus, useStaleReason } from "./cellStatus";
import { CellWheel, type Edges } from "./cellWheel";
import { closeTab } from "./closeTab";
import { goToCell } from "../notebooks/cellNavigation";
import { ParamsStrip } from "../notebooks/ParamsStrip";
import { warnsOnRun } from "../notebooks/NotebookRunButton";
import { activateEditor, onBuffersChanged, textOf } from "./editorStates";
import { cancelActive, formatActive, openSqlTab, runActive } from "./runActions";
import { SqlEditor } from "./SqlEditor";
import { useAskAi } from "./askAi";
import { SqlText } from "./SqlText";
import { databaseKindFor } from "../../state/databaseKind";
import { MAP_TITLE } from "../../state/notebookFile";
import { MapCellBody } from "../schemaMap/MapCell";
import { fullViewButtonId, openFullView } from "../schemaMap/SchemaMapDialog";
import { useSchemaMap } from "../schemaMap/useSchemaMap";

const MOVE_KEYS: Partial<Record<string, -1 | 1>> = { ArrowUp: -1, ArrowDown: 1 };

function AddCell({ after }: { after?: TabId }) {
  return (
    <div className="notebook-add">
      <AddCellMenu after={after} testId="add-cell" />
    </div>
  );
}

const UNDRAGGED: DraggedHeights = { editor: null, results: null };

/** Points a docked heading's way to its cell. */
const DockChevron = () => <ChevronDownIcon size={14} aria-hidden className="notebook-dock-chevron shrink-0 text-dim" />;

/** The heading's right end: the cell's actions, or a docked cell's last run in their place. They fade into each other. */
const CellTrail = ({ children, docked }: { children: ReactNode; docked?: ReactNode }) => (
  <div className="notebook-cell-trail">
    <div className="notebook-cell-actions">{children}</div>
    {docked}
  </div>
);

const CellNumber = ({ id, index }: { id: TabId; index: number }) => (
  <span data-testid={`cell-number-${id}`} className="font-mono text-ui-11 text-dim tabular-nums">
    {cellNumber(index)}
  </span>
);

/** A docked heading goes to its cell on a click. Its press must not activate the cell, which would move the cells under the pointer before the click lands. */
const dockedHeading = (id: TabId) => ({
  onMouseDown: (e: MouseEvent<HTMLElement>) => {
    if (e.currentTarget.closest("[data-docked]")) e.preventDefault();
  },
  onClick: (e: MouseEvent<HTMLElement>) => {
    if (e.currentTarget.closest("[data-docked]")) goToCell(id);
  },
});

function CellTitle({
  id,
  index,
  title,
  active,
  cell,
  onActivate,
  children,
}: {
  id: TabId;
  index: number;
  title: string;
  active: boolean;
  cell: RefObject<HTMLElement | null>;
  onActivate: () => void;
  children?: ReactNode;
}) {
  const [renaming, setRenaming] = useState(false);
  const [draftTitle, setDraftTitle] = useState("");
  return renaming ? (
    <input
      autoFocus
      aria-label="Cell title"
      className="min-w-0 flex-1 rounded border border-control bg-bg px-1 text-ui-12"
      value={draftTitle}
      onChange={(e) => setDraftTitle(e.target.value)}
      onBlur={() => {
        if (draftTitle.trim() && draftTitle.trim() !== title) useWorkspace.getState().renameTab(id, draftTitle.trim());
        setRenaming(false);
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter") e.currentTarget.blur();
        if (e.key === "Escape") setRenaming(false);
      }}
    />
  ) : (
    <button
      type="button"
      data-testid={`tab-${id}`}
      data-tab-id={id}
      data-active={active}
      onClick={() => {
        if (!cell.current?.dataset.docked) onActivate();
      }}
      onKeyDown={(e) => {
        const move = e.altKey ? MOVE_KEYS[e.key] : undefined;
        if (move) {
          e.preventDefault();
          const button = e.currentTarget;
          // React moves a cell by reinserting its nodes, which blurs the title in an engine that drops focus on removal.
          flushSync(() => useWorkspace.getState().moveCell(id, index + move));
          button.focus({ preventScroll: true });
          return;
        }
        const direction = ["ArrowLeft", "ArrowUp"].includes(e.key) ? -1 : ["ArrowRight", "ArrowDown"].includes(e.key) ? 1 : 0;
        if (!direction && e.key !== "Home" && e.key !== "End") return;
        e.preventDefault();
        const titles = [...(cell.current?.parentElement?.querySelectorAll<HTMLButtonElement>("button[data-tab-id]") ?? [])];
        const at = titles.indexOf(e.currentTarget);
        const next = e.key === "Home" ? titles[0] : e.key === "End" ? titles.at(-1) : titles[(at + direction + titles.length) % titles.length];
        next?.focus({ preventScroll: true });
      }}
      onDoubleClick={() => {
        setDraftTitle(title);
        setRenaming(true);
      }}
      className="flex min-w-0 flex-1 items-center gap-2 text-left text-ui-12 font-medium text-fg"
      title={title}
    >
      <span className="min-w-0 truncate">{title}</span>
      {children}
    </button>
  );
}

const MAP_MIN = 220;

type CellProps = { id: TabId; index: number; place: CellPlace; viewport: number };

function MapNotebookCell({ id, index, place, viewport }: CellProps) {
  const map = useSchemaMap(id, true);
  const active = useWorkspace((s) => activeId(s) === id);
  const cell = useRef<HTMLElement>(null);
  const [dragged, setDragged] = useState<number | null>(null);
  if (!map) return null;
  const { tab, db } = map;
  const activate = () => useWorkspace.getState().setActive(id);
  const title = tab.title === MAP_TITLE && db ? `${db.database} · ${map.schema ?? "default schema"}` : tab.title;
  const room = Math.max(MAP_MIN, bodyHeight(viewport, place, Infinity));
  const height = clamp(dragged ?? room, MAP_MIN, room);
  return (
    <>
      <section
        ref={cell}
        data-testid={`notebook-cell-${id}`}
        data-cell={id}
        data-active={active}
        className={cx("notebook-cell", active && "notebook-cell-active")}
        onFocusCapture={() => {
          if (!active) activate();
        }}
        onMouseDown={() => {
          if (!active && !cell.current?.dataset.docked) activate();
        }}
      >
        <div data-testid={`cell-heading-${id}`} className="notebook-cell-heading" {...dockedHeading(id)}>
          <DockChevron />
          <CellNumber id={id} index={index} />
          <NetworkIcon size={14} aria-hidden className="shrink-0 text-keyword" />
          <CellTitle id={id} index={index} title={title} active={active} cell={cell} onActivate={activate}>
            <span className="shrink-0 font-normal text-dim">Schema map</span>
          </CellTitle>
          <CellTrail>
            <IconButton aria-label="Refresh catalog" title="Refresh catalog" disabled={!db} onClick={map.actions.refresh}>
              <RefreshCwIcon size={14} />
            </IconButton>
            <IconButton aria-label="Open full view" title="Open full view" data-testid={fullViewButtonId(id)} onClick={() => openFullView(id)}>
              <Maximize2Icon size={14} />
            </IconButton>
            <IconButton aria-label="Close cell" title="Close cell" onClick={() => void closeTab(id)}>
              <XIcon size={14} />
            </IconButton>
          </CellTrail>
        </div>
        <div className="notebook-cell-body" style={{ height }}>
          <MapCellBody map={map} />
        </div>
      </section>
      <CellResizeHandle
        label={`Resize map in ${title}`}
        testId="cell-map-resize"
        value={height}
        min={MAP_MIN}
        max={room}
        lineColor="bg-transparent"
        onResize={setDragged}
      />
      <AddCell after={id} />
    </>
  );
}

function NotebookCell({ id, index, place, viewport }: CellProps) {
  const previewHeight = useAskAi((s) => (s.state.kind !== "closed" && s.state.session.capture.tabId === id ? s.previewHeight : 0));
  const tab = useWorkspace((s) => s.tabs[id]);
  const active = useWorkspace((s) => activeId(s) === id);
  const codeSize = useWorkspace((s) => s.settings.codeFont.size);
  const density = useWorkspace((s) => s.settings.density);
  const pageSize = useWorkspace((s) => s.settings.tablePageSize);
  const databaseKind = useWorkspace((s) => databaseKindFor(s.tabs[id]?.console.db ?? null, s.configs));
  const environment = useWorkspace((s) => {
    const db = s.tabs[id]?.console.db;
    return db ? (s.configs[db.connectionId]?.environment ?? null) : null;
  });
  const console = useLive((s) => s.consoles[id]);
  const text = useSyncExternalStore(
    onBuffersChanged,
    () => textOf(id),
    () => textOf(id),
  );
  const stale = useStaleReason(id);
  const cell = useRef<HTMLElement>(null);
  const [focusOnActivate, setFocusOnActivate] = useState(active);
  const [dragged, setDragged] = useState<DraggedHeights>(UNDRAGGED);
  const hasResults = (tab?.table != null && active) || (console !== undefined && console.run.kind !== "Idle");
  const rowCounts = console ? rowResults(console.run).map((result) => result.meta.rowCount) : [];
  const largest = rowCounts.length > 0 ? Math.max(...rowCounts) : undefined;
  const table = tab?.table != null;
  const estimate = useRowEstimate(tab);
  const total = tab?.table ? (tab.table.exactRowCount ?? (isFiltered(tab.table.query) ? null : estimate)) : null;
  const picked = useWorkspace((s) => s.activeResult[id]);
  const shown = console ? shownResult(console.run, picked) : undefined;
  const shownKey = shown ? refKey(shown.meta.ref) : "";
  const chart = useWorkspace((s) => s.resultDisplay[id]?.[shownKey]?.display === "chart");
  const heights = cellHeights({
    viewport,
    place,
    lines: text.split("\n").length,
    lineHeight: Math.round(codeSize * 1.54),
    preview: previewHeight,
    results: hasResults
      ? {
          table,
          rows: largest ?? (tab?.table ? pageRows(tab.table.page, pageSize, total) : undefined),
          pageSize,
          rowHeight: gridRowHeight(codeSize, density),
          chrome: Math.round(80 * DENSITY_FACTOR[density]),
          pager: !table && largest !== undefined && hasResultPager(largest),
          chart,
        }
      : null,
    dragged,
  });
  if (!tab) return null;
  const activate = () => {
    setFocusOnActivate(false);
    useWorkspace.getState().setActive(id);
    activateEditor(id);
  };
  const firstLine = text.split("\n").find((line) => line.trim()) ?? "";
  const busy = isBusy(console);
  const pending = hasUncommittedWork(console);
  const cancellable = canCancel(console, databaseKind);
  const editorHandle = {
    label: `Resize query in ${tab.title}`,
    testId: "cell-editor-resize",
    value: heights.editor,
    min: EDITOR_MIN,
    max: heights.editorMax,
    onResize: (px: number | null) => setDragged((current) => ({ ...current, editor: px === null ? null : px - previewHeight })),
  };
  const lowerHandle =
    heights.results === null
      ? editorHandle
      : {
          label: `Resize results in ${tab.title}`,
          testId: "cell-results-resize",
          value: heights.results,
          min: heights.resultsMin,
          max: heights.resultsMax,
          onResize: (px: number | null) => setDragged((current) => ({ ...current, results: px })),
        };
  return (
    <>
      <section
        ref={cell}
        data-testid={`notebook-cell-${id}`}
        data-cell={id}
        data-active={active}
        className={cx("notebook-cell", stale && "notebook-cell-stale", active && "notebook-cell-active")}
        onFocusCapture={() => {
          if (!active) activate();
        }}
      >
        <div data-testid={`cell-heading-${id}`} className="notebook-cell-heading" {...dockedHeading(id)}>
          <DockChevron />
          <CellNumber id={id} index={index} />
          <CellTitle id={id} index={index} title={tab.title} active={active} cell={cell} onActivate={activate}>
            <span data-testid={`cell-summary-${id}`} className="notebook-docked-only min-w-0 flex-1 truncate font-mono text-ui-11 font-normal text-dim">
              {firstLine.trim()}
            </span>
            {stale && (
              <span
                data-testid={`stale-${id}`}
                className="shrink-0 rounded bg-amber/12 px-1.5 py-px text-ui-10 font-medium text-amber"
                title={`${stale} Run this cell to update it.`}
              >
                Stale
              </span>
            )}
          </CellTitle>
          {pending && (
            <span
              className={cx("size-1.5 shrink-0 rounded-full", console?.txn === "Aborted" ? "bg-danger" : "bg-amber")}
              role="img"
              aria-label={console?.txn === "Aborted" ? "Transaction aborted" : "Uncommitted transaction"}
            />
          )}
          <CellTrail docked={console && <RunStatus testId={`cell-run-status-${id}`} run={console.run} picked={picked} className="notebook-docked-only" />}>
            <IconButton
              aria-label="Format SQL"
              title="Format SQL"
              onClick={() => {
                activate();
                void formatActive();
              }}
            >
              <ListIndentIncreaseIcon size={14} />
            </IconButton>
            <IconButton
              data-testid={active ? (cancellable ? "cancel-btn" : "run-btn") : undefined}
              data-environment={cancellable ? undefined : (environment ?? undefined)}
              className={cancellable ? undefined : cx("run-environment", warnsOnRun(environment) && "bg-run hover:bg-run-hover")}
              aria-label={cancellable ? "Stop" : "Run cell"}
              title={cancellable ? "Stop" : "Run cell"}
              disabled={busy && !cancellable}
              onClick={() => {
                activate();
                if (cancellable) cancelActive();
                else runActive({ kind: "all" });
              }}
            >
              {cancellable ? <SquareIcon fill="currentColor" size={11} /> : <PlayIcon fill="currentColor" size={13} className="text-run-icon" />}
            </IconButton>
            <IconButton
              aria-label="Duplicate cell"
              title="Duplicate cell"
              onClick={() => openSqlTab({ db: tab.console.db, schema: tab.console.schema, text, title: `${tab.title} copy` })}
            >
              <CopyPlusIcon size={14} />
            </IconButton>
            <IconButton aria-label="Close cell" title="Close cell" onClick={() => void closeTab(id)}>
              <XIcon size={14} />
            </IconButton>
          </CellTrail>
        </div>
        <div className="notebook-cell-body">
          <div
            className="notebook-editor"
            style={{ height: heights.editor }}
            onMouseDownCapture={(event) => {
              if (active || event.button !== 0) return;
              // The preview would take focus itself, then lose it as the shared editor replaces it.
              event.preventDefault();
              const pos = EditorView.findFromDOM(event.currentTarget)?.posAtCoords({ x: event.clientX, y: event.clientY }, false);
              goToCell(id, pos === undefined ? undefined : () => pos);
            }}
          >
            {active ? (
              <SqlEditor tabId={id} autoFocus={focusOnActivate} />
            ) : (
              <SqlText mode="view" wrap={false} text={text} databaseKind={databaseKind} label={`SQL in ${tab.title}`} testId={`cell-preview-${id}`} />
            )}
          </div>
          {heights.results !== null && (
            <>
              <CellResizeHandle {...editorHandle} lineColor="bg-border" />
              <div
                className="notebook-results"
                style={{ height: heights.results }}
                onMouseDown={() => {
                  if (!active) activate();
                }}
              >
                <ResultsPane tabId={id} />
              </div>
            </>
          )}
        </div>
      </section>
      <CellResizeHandle {...lowerHandle} lineColor="bg-transparent" />
      <AddCell after={id} />
    </>
  );
}

function CellOf(props: CellProps) {
  const map = useWorkspace((s) => isMapCell(s.tabs[props.id]));
  return map ? <MapNotebookCell {...props} /> : <NotebookCell {...props} />;
}

/** The active cell, except that a press holds it until after the click, so the cells never move under the pointer. */
function useFocusAfterClick() {
  const active = useWorkspace(activeId);
  const [focused, setFocused] = useState(active);
  const pressed = useRef(false);
  useLayoutEffect(() => {
    if (!pressed.current) setFocused(active);
  }, [active]);
  useEffect(() => {
    const release = () => {
      if (!pressed.current) return;
      pressed.current = false;
      setTimeout(() => setFocused(activeId(useWorkspace.getState())), 0);
    };
    window.addEventListener("pointerup", release, true);
    window.addEventListener("pointercancel", release, true);
    return () => {
      window.removeEventListener("pointerup", release, true);
      window.removeEventListener("pointercancel", release, true);
    };
  }, []);
  const onPointerDownCapture = () => {
    pressed.current = true;
  };
  return { focused, onPointerDownCapture };
}

/** The notebook's inset at one end, with the edges of up to two cells beyond a docked heading. Edges fade in and out. */
function CellEdges({ side, count }: { side: "above" | "below"; count: number }) {
  return (
    <div aria-hidden data-testid={`cell-edges-${side}`} data-count={count} className={`cell-edges cell-edges-${side}`}>
      <span />
      <span />
    </div>
  );
}

const NO_EDGES: Edges = { above: 0, below: 0 };

const restsFocus = (frame: HTMLElement) => document.activeElement === document.body || frame.contains(document.activeElement);

function CellStack({ cells }: { cells: readonly TabId[] }) {
  const frame = useRef<HTMLDivElement>(null);
  const scroller = useRef<HTMLDivElement>(null);
  const stack = useRef<HTMLDivElement>(null);
  const wheel = useRef<CellWheel | null>(null);
  const { focused, onPointerDownCapture } = useFocusAfterClick();
  const [viewport, setViewport] = useState(0);
  const [edges, setEdges] = useState(NO_EDGES);
  useLayoutEffect(() => {
    const [el, around] = [scroller.current, frame.current];
    if (!el || !around) return;
    const turned = new CellWheel(el, around, {
      go: (id) => {
        // Typing follows the wheel to the next cell, unless it is going somewhere else, such as the assistant.
        if (restsFocus(around)) goToCell(id);
        else useWorkspace.getState().setActive(id);
      },
      reduced: () => document.documentElement.dataset.motion === "reduced",
      onEdges: setEdges,
    });
    wheel.current = turned;
    return () => {
      wheel.current = null;
      turned.destroy();
    };
  }, []);
  useLayoutEffect(() => {
    const [el, content] = [scroller.current, stack.current];
    if (!el || !content) return;
    const measure = () => {
      setViewport(el.clientHeight);
      wheel.current?.layout();
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    observer.observe(content);
    return () => observer.disconnect();
  }, []);
  useLayoutEffect(() => {
    if (focused && cells.includes(focused)) wheel.current?.settle(focused);
  }, [focused, cells, viewport]);
  return (
    <div ref={frame} className="notebook-frame">
      <div ref={scroller} data-testid="notebook" className="notebook-workspace" onPointerDownCapture={onPointerDownCapture}>
        <div ref={stack} className="notebook-stack">
          {cells.map((id, index) => (
            <CellOf key={id} id={id} index={index} place={{ first: index === 0, last: index === cells.length - 1 }} viewport={viewport} />
          ))}
        </div>
      </div>
      <CellEdges side="above" count={edges.above} />
      <CellEdges side="below" count={edges.below} />
      <CellRail cells={cells} active={focused} />
    </div>
  );
}

const NO_CELLS: TabId[] = [];

export function NotebookWorkspace() {
  const notebook = useWorkspace((s) => shownNotebook(s)?.id);
  const cells = useWorkspace((s) => shownNotebook(s)?.cells ?? NO_CELLS);
  if (!notebook || cells.length === 0) {
    return (
      <div data-testid="notebook" className="notebook-start">
        <StartCommands />
      </div>
    );
  }
  return (
    <div className="notebook">
      <ParamsStrip id={notebook} />
      <CellStack key={notebook} cells={cells} />
    </div>
  );
}
