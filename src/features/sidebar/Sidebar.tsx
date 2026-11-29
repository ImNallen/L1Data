import { ChartNoAxesColumnIcon, DatabaseIcon, LibraryBigIcon, PlusIcon, SettingsIcon, type LucideIcon } from "lucide-react";
import { useMemo, useRef, useState, type KeyboardEvent, type PointerEvent, type RefObject } from "react";
import type { DatabaseRef } from "../../ipc/bindings";
import { useCatalog, viewFor } from "../../state/catalog";
import { dbKey } from "../../state/dbKey";
import { instanceOf, useLive } from "../../state/live";
import { DEFAULT_PANEL_SIZES, shownDb, useWorkspace } from "../../state/workspace";
import { cx, IconButton } from "../../ui/primitives";
import type { HostedWindow } from "../../shell/hostedWindow";
import { WINDOW_HEADER_HEIGHT, windowLeadingInset } from "../../shell/WindowEdgeActions";
import { UpdateButton } from "../updates/UpdateButton";
import { schemaCount, type ShownCount } from "./pickers";
import { PickerHost, PickerPill, useIsPickerOpen, type PickerTarget } from "./VisibilityPopover";
import { ConnectionTree } from "./ConnectionTree";

const MIN_HALF = 140;

/**
 * The border between the databases and the objects is the resize handle: it turns blue on hover. Drag it, or focus it
 * and press the arrow keys, to share the height differently. Double-click returns to an even split.
 */
function SplitHandle({ container }: { container: RefObject<HTMLElement | null> }) {
  const split = useWorkspace((s) => s.layout.sidebarSplit);
  const setLayout = useWorkspace((s) => s.setLayout);
  const [dragging, setDragging] = useState(false);
  const bounds = () => {
    const height = container.current?.clientHeight ?? 0;
    const min = height > 2 * MIN_HALF ? (MIN_HALF / height) * 100 : 20;
    return [min, 100 - min] as const;
  };
  const set = (percent: number) => {
    const [min, max] = bounds();
    setLayout({ sidebarSplit: Math.round(Math.min(max, Math.max(min, percent))) });
  };
  const fromPointer = (e: PointerEvent<HTMLDivElement>) => {
    const rect = container.current?.getBoundingClientRect();
    if (rect && rect.height > 0) set(((e.clientY - rect.top) / rect.height) * 100);
  };
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const step = { ArrowUp: -5, ArrowDown: 5 }[e.key];
    if (step !== undefined) set(split + step);
    else if (e.key === "Home") set(0);
    else if (e.key === "End") set(100);
    else return;
    e.preventDefault();
  };
  const [min, max] = bounds();
  return (
    <div
      role="separator"
      tabIndex={0}
      aria-orientation="horizontal"
      aria-label="Resize database list"
      aria-valuenow={split}
      aria-valuemin={Math.round(min)}
      aria-valuemax={Math.round(max)}
      data-testid="sidebar-split"
      data-dragging={dragging || undefined}
      onPointerDown={(e) => {
        e.currentTarget.setPointerCapture(e.pointerId);
        setDragging(true);
      }}
      onPointerMove={(e) => dragging && fromPointer(e)}
      onPointerUp={(e) => {
        e.currentTarget.releasePointerCapture(e.pointerId);
        setDragging(false);
      }}
      onPointerCancel={() => setDragging(false)}
      onKeyDown={onKeyDown}
      onDoubleClick={() => set(DEFAULT_PANEL_SIZES.sidebarSplit)}
      className="relative z-10 h-px shrink-0 cursor-row-resize bg-border outline-none transition-[background-color,scale] duration-100 after:absolute after:inset-x-0 after:-inset-y-1 hover:scale-y-200 hover:bg-run focus-visible:scale-y-200 focus-visible:bg-focus data-dragging:scale-y-200 data-dragging:bg-run"
    />
  );
}

/** Before the first connection, the database list is the first step. */
function FirstConnection({ onAdd }: { onAdd: () => void }) {
  return (
    <div className="mx-3 mt-3 flex flex-col items-center gap-2 rounded-lg border border-dashed border-control px-4 py-5 text-center">
      <DatabaseIcon size={20} className="text-dim" />
      <h2 className="text-ui-13 font-semibold">Connect a database</h2>
      <p className="text-ui-11.5 leading-relaxed text-dim">Add a PostgreSQL or SQL Server connection to begin.</p>
      <button type="button" onClick={onAdd} className="mt-1 h-7 rounded-md bg-run px-3 text-ui-12 font-medium text-run-fg hover:bg-run-hover">
        New connection
      </button>
    </div>
  );
}

function ChooseSchemas({ db, count }: { db: DatabaseRef; count: ShownCount }) {
  const target: PickerTarget = { kind: "schemas", db };
  return <PickerPill target={target} active={useIsPickerOpen(target)} count={count} label="Choose schemas" testId="empty-schema-picker" />;
}

/** Focuses itself before it opens a surface, because WebKit doesn't focus a clicked button, and the surface returns focus to it on close. */
function SidebarAction({ testId, label, icon: Icon, onOpen }: { testId: string; label: string; icon: LucideIcon; onOpen: () => void }) {
  return (
    <IconButton
      data-testid={testId}
      aria-label={label}
      title={label}
      onClick={(e) => {
        e.currentTarget.focus();
        onOpen();
      }}
    >
      <Icon size={15} />
    </IconButton>
  );
}

export function Sidebar({ hosted }: { hosted: HostedWindow | null }) {
  const configs = useWorkspace((s) => s.configs);
  const shown = useWorkspace(shownDb);
  const inNotebook = useWorkspace((s) => s.shown.kind === "notebook");
  const showDatabase = useWorkspace((s) => s.showDatabase);
  const open = useWorkspace((s) => s.open);
  const openQueries = useWorkspace((s) => s.openQueries);
  const openSettings = useWorkspace((s) => s.openSettings);
  const split = useWorkspace((s) => s.layout.sidebarSplit);
  const root = useRef<HTMLElement>(null);
  const first = Object.values(configs)[0];
  // The start commands with no database chosen browse the first connection's database. A notebook with no connection browses none.
  const db = useMemo(() => shown ?? (!inNotebook && first ? { connectionId: first.id, database: first.database } : null), [shown, inNotebook, first]);
  const catalog = useCatalog((s) => viewFor(s.views, db)?.catalog);
  const databaseState = useLive((s) => (db ? instanceOf(s.connections[db.connectionId])?.databases.find((d) => d.name === db.database) : undefined));
  const shownSchemas = databaseState ? schemaCount(databaseState, catalog) : null;
  const databaseScope = useMemo(() => ({ kind: "databases" as const, selected: db, select: showDatabase }), [db, showDatabase]);
  const objectScope = useMemo(() => db && { kind: "objects" as const, db }, [db]);
  const tree = useRef<HTMLDivElement>(null);
  const objects = useRef<HTMLDivElement>(null);
  return (
    <aside ref={root} data-testid="sidebar-root" className="database-sidebar flex h-full flex-col bg-sidebar">
      <section className="flex min-h-0 flex-col" style={{ height: `${split}%` }}>
        <div
          data-testid="sidebar-header"
          data-tauri-drag-region="deep"
          className={cx("flex shrink-0 items-center gap-1 pr-3", WINDOW_HEADER_HEIGHT, windowLeadingInset(hosted))}
        >
          <div aria-hidden className="size-7 shrink-0" />
          <div className="flex-1" />
          <SidebarAction testId="open-queries" label="Queries" icon={LibraryBigIcon} onOpen={() => openQueries()} />
          <SidebarAction testId="new-connection" label="New connection" icon={PlusIcon} onOpen={() => open({ kind: "connection", editing: null })} />
        </div>
        {first ? <ConnectionTree ref={tree} scope={databaseScope} /> : <FirstConnection onAdd={() => open({ kind: "connection", editing: null })} />}
      </section>
      <SplitHandle container={root} />
      <section className="flex min-h-0 flex-1 flex-col">
        {db && shownSchemas?.shown === 0 ? (
          <div className="flex flex-col items-center gap-2 px-4 py-8 text-ui-12 text-dim">
            <p>No schemas shown</p>
            <ChooseSchemas key={dbKey(db)} db={db} count={shownSchemas} />
          </div>
        ) : objectScope ? (
          <ConnectionTree ref={objects} scope={objectScope} />
        ) : (
          <p className="px-6 pt-12 text-center text-ui-11.5 leading-relaxed text-dim">Choose a database to browse its tables, views, and routines.</p>
        )}
      </section>
      <div data-testid="sidebar-footer" className="flex h-11 shrink-0 items-center gap-1 px-3">
        <SidebarAction testId="open-settings" label="Settings" icon={SettingsIcon} onOpen={() => openSettings()} />
        <SidebarAction testId="open-usage" label="Usage" icon={ChartNoAxesColumnIcon} onOpen={() => open({ kind: "usage" })} />
        <div className="flex-1" />
        <UpdateButton />
      </div>
      <PickerHost />
    </aside>
  );
}
