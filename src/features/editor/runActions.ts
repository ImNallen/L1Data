import { Prec, type EditorState } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
import {
  commands,
  type ConsoleConfig,
  type DatabaseRef,
  type DatabaseKind,
  type ParamValue,
  type ResultRef,
  type RunAccepted,
  type RunError,
  type RunMode,
  type RunRequest,
  type RunTarget,
  type Settings,
  type TabId,
  type TableQuery,
  type TableScript,
  type TxnMode,
  type WriteConfirmation,
  type WriteDigest,
} from "../../ipc/bindings";
import { applyErrorText, changedRowText, configureErrorText, runErrorText, settingsErrorText, txnErrorText } from "../../ipc/errors";
import { databaseKindFor } from "../../state/databaseKind";
import { homeDb, resolveDb, sameDb } from "../../state/dbKey";
import { useLive } from "../../state/live";
import { MAP_TITLE } from "../../state/notebookFile";
import { notebookOf } from "../../state/notebooks";
import { dropRowCaches } from "../../state/rowCache";
import { canCancel, isBusy } from "../../state/status";
import {
  dropStale,
  markStale,
  NO_EDITS,
  pendingCount,
  sameTable,
  stagingSettled,
  toChanges,
  useTableEdits,
  type EditTable,
  type TableEdits,
} from "../../state/tableEdits";
import { useCatalog, viewFor } from "../../state/catalog";
import { editTarget } from "../results/editTarget";
import { forgetEditSupport, useEditSupport } from "../../state/editSupport";
import {
  EMPTY_QUERY,
  activeId,
  activeQueryTab,
  activeTab,
  confirm,
  isMapCell,
  isSqlTab,
  isTableTab,
  nextUntitled,
  tabTarget,
  useWorkspace,
  type ConsoleTarget,
  type MapCell,
  type RelationRef,
  type SqlTab,
  type Tab,
  type TableTab,
} from "../../state/workspace";
import {
  applyFormatEdit,
  cursorAnchor,
  cursorOf,
  dropEditor,
  editorStateOf,
  flashRanges,
  insertAtCursor,
  installEditorBehavior,
  onBuffersChanged,
  seedEditor,
  showDiagnostics,
  showRunTarget,
  textOf,
} from "./editorStates";
import { closeChooser, openChooser } from "./chooserState";
import { cancelStaleParams, finishParams, resolveParams } from "./paramsState";
import { heldWrites, plural, runQuestion, shownWrites } from "./writeQuestions";
import { docText } from "./docText";
import { installCellReferences, notebookSources, refreshReferences } from "../notebooks/cellReferences";
import { cellNavigation } from "../notebooks/cellNavigation";
import { forgetMapView } from "../schemaMap/views";

const ws = () => useWorkspace.getState();
const notify = (text: string) => ws().notify(text);

function consoleConfig({ db, mode, schema }: ConsoleTarget): ConsoleConfig | null {
  return db && { connectionId: db.connectionId, database: db.database, schema: schema ?? null, mode };
}

function sameConfig(a: ConsoleConfig, b: ConsoleConfig): boolean {
  return a.connectionId === b.connectionId && a.database === b.database && a.schema === b.schema && a.mode === b.mode;
}

export async function ensureConsole(tab: SqlTab): Promise<boolean> {
  const config = consoleConfig(tab.console);
  if (!config) {
    notify("Choose a connection for this tab.");
    return false;
  }
  const live = useLive.getState().consoles[tab.id];
  if (!live || !sameConfig(live.config, config)) {
    const res = await commands.consoleConfigure(tab.id, config);
    if (res.status === "error") {
      notify(configureErrorText(res.error));
      return false;
    }
  }
  return ws().tabs[tab.id]?.console === tab.console;
}

const runIntents = new Map<TabId, symbol>();

const sent = new Map<TabId, { runId: number; text: string }>();

/** Each tab's last script, as sent, so Submit can show what it saved by running that script again. */
const scripts = new Map<TabId, { runId: number; request: RunRequest }>();

const tableScripts = new Map<string, TableScript>();
const tableScriptKey = (db: DatabaseRef, schema: string, table: string) => JSON.stringify([db.connectionId, databaseKindFor(db, ws().configs), schema, table]);

export async function browseTemplate(db: DatabaseRef, schema: string, table: string): Promise<string | null> {
  const key = tableScriptKey(db, schema, table);
  const cached = tableScripts.get(key);
  if (cached !== undefined) return cached.text;
  const res = await commands.tableScript(db, schema, table);
  if (key !== tableScriptKey(db, schema, table)) return null;
  if (res.status === "error") {
    notify(res.error);
    return null;
  }
  tableScripts.set(key, res.data);
  return res.data.text;
}

export function isBrowsing(tab: Tab): tab is TableTab {
  return (
    isTableTab(tab) &&
    tableScripts.get(tableScriptKey(tab.console.db, tab.table.schema, tab.table.table))?.acceptedTexts.includes(textOf(tab.id).trim()) === true
  );
}

export function textTarget(tab: Tab): { db: DatabaseRef | null; databaseKind: DatabaseKind } {
  const db = tabTarget(tab);
  return { db, databaseKind: databaseKindFor(db, ws().configs) };
}

function sameTextTarget(id: TabId, target: ReturnType<typeof textTarget>): boolean {
  const tab = ws().tabs[id];
  return tab !== undefined && sameDb(tabTarget(tab), target.db) && textTarget(tab).databaseKind === target.databaseKind;
}

export function selectionTarget(state: EditorState): RunTarget {
  const sel = state.selection.main;
  return sel.empty ? { kind: "cursor", offset: sel.head } : { kind: "selection", from: sel.from, to: sel.to };
}

/** Formats the statements the selection touches, or the statement ⌘↵ would run, as one undoable edit. */
export async function formatActive(): Promise<void> {
  const tab = activeQueryTab(ws());
  if (!tab || isBrowsing(tab)) return;
  const id = tab.id;
  const state = editorStateOf(id);
  const target = textTarget(tab);
  const res = await commands.editorFormat(state.doc.toString(), selectionTarget(state), target.databaseKind);
  if (activeId(ws()) !== id || !sameTextTarget(id, target)) return;
  if (res.status === "error") {
    if (res.error.kind === "Unsafe") notify("Couldn't format this statement safely.");
    if (res.error.kind === "Unsupported") notify("Formatting is not supported for this SQL construct.");
    return;
  }
  const { from, to, insert } = res.data;
  const stale = editorStateOf(id).doc !== state.doc;
  const unchanged = state.doc.sliceString(from, to) === insert;
  if (stale || unchanged) return;
  applyFormatEdit(id, res.data);
}

type CountContext = { tab: TableTab; text: string; pageSize: number; intent: symbol };
type PageTarget = { page: number; exactRowCount?: number; countContext?: CountContext; intent: symbol };
type PageQueue = { intent: symbol; pendingNativeCount?: symbol; target?: PageTarget };

function isCurrentCount({ tab, text, pageSize, intent }: CountContext): boolean {
  const current = ws().tabs[tab.id];
  return (
    queuedPages.get(tab.id)?.intent === intent &&
    isTableTab(current) &&
    current.console === tab.console &&
    current.table === tab.table &&
    textOf(tab.id) === text &&
    ws().settings.tablePageSize === pageSize
  );
}

const queuedPages = new Map<TabId, PageQueue>();

function nextPageIntent(tabId: TabId): PageQueue {
  const queue: PageQueue = { intent: Symbol(), pendingNativeCount: queuedPages.get(tabId)?.pendingNativeCount };
  queuedPages.set(tabId, queue);
  return queue;
}

function deferPageForPendingWork(tabId: TabId, target: PageTarget | undefined): boolean {
  const queue = queuedPages.get(tabId);
  if (!isBusy(useLive.getState().consoles[tabId]) && !queue?.pendingNativeCount) return false;
  if (target && queue) queue.target = target;
  return true;
}

/** The answer holds only for the target it named, so a target changed meanwhile drops the run. */
async function writesConfirmed(tab: Tab, asked: WriteConfirmation, mode: RunMode): Promise<boolean> {
  const ok = await confirm(runQuestion(asked, mode, databaseKindFor(tabTarget(tab), ws().configs) === "SqlServer"));
  return ok && ws().tabs[tab.id]?.console === tab.console;
}

async function runTab(tabId: TabId, target?: PageTarget, script?: RunTarget, mode: RunMode = "Run"): Promise<void> {
  const tab = ws().tabs[tabId];
  if (!isSqlTab(tab)) return;
  if (target && queuedPages.get(tabId)?.intent !== target.intent) return;
  if (target?.countContext && !isCurrentCount(target.countContext)) return;
  if (target && !isBrowsing(tab)) return;
  if (deferPageForPendingWork(tabId, target)) return;
  const intent = Symbol();
  runIntents.set(tabId, intent);
  finishParams(null);
  const state = editorStateOf(tabId);
  const destination = textTarget(tab);
  const browsing = isBrowsing(tab);
  const valid = () =>
    runIntents.get(tabId) === intent &&
    (browsing || activeId(ws()) === tabId) &&
    ws().tabs[tabId]?.console === tab.console &&
    editorStateOf(tabId).doc === state.doc &&
    (browsing || editorStateOf(tabId).selection.eq(state.selection)) &&
    sameTextTarget(tabId, destination) &&
    (browsing || (ws().overlay.kind === "none" && ws().screen.kind === "workspace"));
  if (!(await ensureConsole(tab)) || (target && !isBrowsing(tab))) return;
  if (target && queuedPages.get(tabId)?.intent !== target.intent) return;
  if (target?.countContext && !isCurrentCount(target.countContext)) return;
  if (deferPageForPendingWork(tabId, target)) return;

  if (!valid()) return;
  let request: RunRequest;
  if (isBrowsing(tab)) {
    const { schema, table, page, query } = tab.table;
    request = { kind: "tablePage", schema, table, page: target?.page ?? page, query };
  } else {
    const text = state.doc.toString();
    const runTarget = script ?? selectionTarget(state);
    const cells = notebookSources(tabId);
    const discovered = await commands.scriptParams(text, runTarget, destination.databaseKind, cells);
    if (!valid()) return;
    if (discovered.status === "error") {
      notify(runErrorText(discovered.error));
      return;
    }
    const notebook = notebookOf(ws().notebooks, tabId);
    if (!notebook) return;
    const db = destination.db;
    const description = db ? `${ws().configs[db.connectionId]?.name ?? db.connectionId} / ${db.database}` : "";
    const params = await resolveParams(notebook.id, discovered.data, description, valid);
    if (!params || !valid()) return;
    request = scriptRequest(tabId, text, runTarget, mode, params);
  }

  const result = await sendRun(tab, request, null, valid);
  if (result.kind === "refused") notify(runErrorText(result.error));
  if (result.kind !== "accepted") return;
  if (target?.countContext && !isCurrentCount(target.countContext)) return;
  if (target && request.kind === "tablePage") ws().setTablePage(tabId, target.page, target.exactRowCount);
}

/** What became of one send. `dropped`: nothing ran, because the user said no or `valid` failed. */
export type Sent = { kind: "accepted"; run: RunAccepted } | { kind: "refused"; error: RunError } | { kind: "dropped" };

export function scriptRequest(tabId: TabId, text: string, target: RunTarget, mode: RunMode, params: ParamValue[]): RunRequest {
  return { kind: "script", text, target, mode, params, cells: notebookSources(tabId) };
}

/** Runs the whole cell, as a notebook run does: no prompt and no focus checks. */
export async function runCell(id: TabId, params: ParamValue[], digest: WriteDigest | null, valid: () => boolean): Promise<Sent> {
  const tab = ws().tabs[id];
  if (!isSqlTab(tab) || !(await ensureConsole(tab)) || !valid()) return { kind: "dropped" };
  const request = scriptRequest(id, textOf(id), { kind: "all" }, "Run", params);
  return sendRun(tab, request, digest, () => valid() && ws().tabs[id]?.console === tab.console);
}

/**
 * The one way a run reaches the engine. It sends with `digest`, then asks the cell's own question for as long as the
 * engine asks, and drops the run when the user says no or `valid` fails. An accepted script clears its Stale mark and
 * shows its errors.
 */
async function sendRun(tab: Tab, request: RunRequest, digest: WriteDigest | null, valid: () => boolean): Promise<Sent> {
  const mode = request.kind === "script" ? request.mode : "Run";
  if (request.kind === "script") showDiagnostics(tab.id, []);
  let res = await commands.consoleRun(tab.id, request, digest);
  while (res.status === "error" && res.error.kind === "ConfirmWrites") {
    if (!(await writesConfirmed(tab, res.error.confirmation, mode)) || !valid()) return { kind: "dropped" };
    res = await commands.consoleRun(tab.id, request, res.error.confirmation.digest);
  }
  if (res.status === "error") return { kind: "refused", error: res.error };
  if (request.kind === "script") {
    sent.set(tab.id, { runId: res.data.runId, text: request.text });
    scripts.set(tab.id, { runId: res.data.runId, request });
    const used = new Set(res.data.usedParams);
    ws().setRunInputs(tab.id, { sources: res.data.sources, params: request.params.filter((p) => used.has(p.name)) });
    if (textOf(tab.id) === request.text) flashRanges(tab.id, res.data.statements);
    showRunErrors(useLive.getState());
  } else {
    ws().setRunInputs(tab.id, { sources: [], params: [] });
  }
  return { kind: "accepted", run: res.data };
}

export function explainActive(mode: "Explain" | "ExplainAnalyze"): void {
  const tab = activeQueryTab(ws());
  if (!tab || isBrowsing(tab)) return;
  void runTab(tab.id, undefined, undefined, mode);
}

/** Runs the selection or the statement at the cursor, or `script` when given. A browsing table tab loads its page. */
export function runActive(script?: RunTarget): void {
  const tab = activeQueryTab(ws());
  if (tab) void runTab(tab.id, undefined, script);
}

/**
 * Runs the selection or the statement at the cursor. With no statement at the cursor (a blank line), or with `ask` and several
 * statements, it opens the chooser instead.
 */
export async function runOrChoose(ask = false): Promise<void> {
  const tab = activeQueryTab(ws());
  if (!tab) return;
  const id = tab.id;
  const state = editorStateOf(id);
  const sel = state.selection.main;
  if (isBrowsing(tab) || !sel.empty) return runActive();
  if (isBusy(useLive.getState().consoles[id]) || !(await ensureConsole(tab))) return;
  const text = state.doc.toString();
  const target = textTarget(tab);
  const outline = await commands.scriptOutline(text, sel.head, target.databaseKind);
  const now = editorStateOf(id);
  if (activeId(ws()) !== id || !sameTextTarget(id, target) || now.doc !== state.doc || !now.selection.main.empty || now.selection.main.head !== sel.head)
    return;
  const { statements, atCursor } = outline;
  if (statements.length === 0 || (atCursor !== null && (!ask || statements.length < 2))) return runTab(id, undefined, { kind: "cursor", offset: sel.head });
  const anchor = cursorAnchor();
  if (!anchor) return;
  const above = statements.findLastIndex((r) => r.to <= sel.head);
  openChooser({ tabId: id, text, statements, unitKind: outline.unitKind, active: { kind: "statement", index: atCursor ?? Math.max(above, 0) }, anchor });
}

export function cancelActive(): boolean {
  const id = activeQueryTab(ws())?.id;
  if (!id || !canCancel(useLive.getState().consoles[id], databaseKindFor(tabTarget(ws().tabs[id]), ws().configs))) return false;
  cancelCell(id);
  return true;
}

/** Says that a SQL Server cancel resets the session. The engine ignores a cancel of an idle cell. */
export function cancelCell(id: TabId): void {
  queuedPages.delete(id);
  const work = useLive.getState().consoles[id]?.work;
  if (databaseKindFor(tabTarget(ws().tabs[id]), ws().configs) === "SqlServer" && work !== "Import" && work !== "Edit")
    notify("Cancelling SQL Server resets this session. Earlier commits remain committed; the last transaction outcome may be unknown.");
  void commands.consoleCancel(id);
}

async function commitConfirmed(tab: Tab, asked: WriteConfirmation): Promise<boolean> {
  const { statements, note } = shownWrites(asked);
  const ok = await confirm({
    title: "Commit on Production?",
    body: [heldWrites(asked, (it) => `this commit keeps ${it}`), note].filter(Boolean).join(" "),
    statements,
    confirmLabel: "Commit writes",
  });
  return ok && ws().tabs[tab.id]?.console === tab.console;
}

export async function endTransaction(tabId: TabId, verb: "commit" | "rollback"): Promise<void> {
  if (verb === "rollback") {
    const res = await commands.consoleRollback(tabId);
    if (res.status === "error") notify(txnErrorText(res.error));
    return;
  }
  const tab = ws().tabs[tabId];
  let res = await commands.consoleCommit(tabId, null);
  while (tab && res.status === "error" && res.error.kind === "ConfirmWrites") {
    if (!(await commitConfirmed(tab, res.error.confirmation))) return;
    res = await commands.consoleCommit(tabId, res.error.confirmation.digest);
  }
  if (res.status === "error") notify(txnErrorText(res.error));
}

async function reconfigure(tabId: TabId, patch: Partial<Pick<ConsoleTarget, "mode" | "schema">>) {
  const tab = ws().tabs[tabId];
  if (!tab) return;
  const target = { ...tab.console, ...patch };
  const config = consoleConfig(target);
  if (config && useLive.getState().consoles[tabId]) {
    const res = await commands.consoleConfigure(tabId, config);
    if (res.status === "error") {
      notify(configureErrorText(res.error));
      return;
    }
  }
  ws().patchConsole(tabId, patch);
}

export const setTabSchema = (tabId: TabId, schema: string | null) => reconfigure(tabId, { schema });

export const setTabMode = (tabId: TabId, mode: TxnMode) => reconfigure(tabId, { mode });

function defaultTarget(): DatabaseRef | null {
  const s = ws();
  if (s.shown.kind === "notebook") return s.notebooks[s.shown.id]?.db ?? null;
  if (s.shown.db) return s.shown.db;
  const live = useLive.getState().connections;
  const configs = Object.values(s.configs);
  const config = configs.find((c) => live[c.id]?.status.kind === "Connected") ?? configs[0];
  return config ? homeDb(config, live[config.id]) : null;
}

function newConsole(opts: { db?: DatabaseRef | null; schema?: string | null }): ConsoleTarget {
  const schema = newSchema(opts);
  const target = opts.db === undefined ? defaultTarget() : opts.db;
  const db = target && resolveDb(target, useLive.getState().connections[target.connectionId]);
  return { db, mode: "AutoCommit", ...(schema && { schema }) };
}

function newSchema(opts: { db?: DatabaseRef | null; schema?: string | null }): string | null | undefined {
  if (opts.schema !== undefined) return opts.schema;
  if (opts.db !== undefined) return undefined;
  return activeTab(ws())?.console.schema;
}

/** Opens a SQL cell in the notebook for its database, at the end or right after `after`, and shows that notebook. */
/** `newNotebook` starts a notebook with the cell even when its database has one. */
export function openSqlTab(
  opts: { db?: DatabaseRef | null; schema?: string | null; text?: string; title?: string; after?: TabId; newNotebook?: boolean } = {},
): TabId {
  const id = crypto.randomUUID();
  seedEditor(id, opts.text ?? "");
  const tab: Tab = { id, title: opts.title ?? nextUntitled(Object.values(ws().tabs)), console: newConsole(opts), table: null };
  if (opts.newNotebook) ws().addNotebook(tab);
  else ws().addTab(tab, opts.after);
  return id;
}

export function openMapTab(opts: { db?: DatabaseRef | null; schema?: string | null; after?: TabId; title?: string; map?: MapCell } = {}): TabId {
  const id = crypto.randomUUID();
  const map = { columns: opts.map?.columns ?? "All" };
  ws().addTab({ id, title: opts.title ?? MAP_TITLE, console: newConsole(opts), table: null, map }, opts.after);
  return id;
}

export function insertIntoActive(text: string): boolean {
  const tab = activeTab(ws());
  if (!tab) return false;
  if (isMapCell(tab)) openSqlTab({ text, after: tab.id });
  else insertAtCursor(tab.id, text);
  return true;
}

/** Opens the rows behind one row of a query result in a new cell after the result's own, and runs it. */
export async function openDrill(r: ResultRef, row: number): Promise<void> {
  const tab = ws().tabs[r.tabId];
  if (!tab) return;
  const res = await commands.resultDrill(r, { kind: "Row", row, title: tab.title });
  if (res.status === "error") {
    notify(res.error.kind === "Unsupported" ? res.error.reason : "The result is gone. Run the query again.");
    return;
  }
  openSqlTab({ db: res.data.db, schema: res.data.schema, text: res.data.sql, after: tab.id });
  runActive({ kind: "all" });
}

export async function openTableTab(ref: RelationRef, query?: TableQuery, after?: TabId): Promise<TabId | null> {
  const reusable = (t: TableTab) => query === undefined || (pendingCount(useTableEdits.getState().byTab[t.id] ?? NO_EDITS) === 0 && isBrowsing(t));
  const findOpen = () =>
    Object.values(ws().tabs).find(
      (t): t is TableTab => isTableTab(t) && sameDb(t.console.db, ref.db) && t.table.schema === ref.schema && t.table.table === ref.relation && reusable(t),
    );
  const show = (tab: TableTab) => {
    ws().setActive(tab.id);
    if (query) updateTableQuery(tab.id, () => query);
    return tab.id;
  };
  const existing = findOpen();
  ws().select(ref);
  if (existing) return show(existing);
  const template = await browseTemplate(ref.db, ref.schema, ref.relation);
  if (template === null) return null;
  const opened = findOpen();
  if (opened) return show(opened);
  const id = crypto.randomUUID();
  seedEditor(id, template);
  ws().addTab(
    {
      id,
      title: ref.relation,
      console: { db: ref.db, mode: "AutoCommit" },
      table: { schema: ref.schema, table: ref.relation, page: 0, query: query ?? EMPTY_QUERY },
    },
    after,
  );
  return id;
}

const loadedTables = new Set<TabId>();

// Loads only as a page, so a restored tab whose saved text is no longer the browse query never runs that text unasked.
export async function loadTableOnce(tabId: TabId): Promise<void> {
  const tab = ws().tabs[tabId];
  if (loadedTables.has(tabId) || !isTableTab(tab)) return;
  const key = tableScriptKey(tab.console.db, tab.table.schema, tab.table.table);
  const template = await browseTemplate(tab.console.db, tab.table.schema, tab.table.table);
  const current = ws().tabs[tabId];
  if (
    template === null ||
    loadedTables.has(tabId) ||
    !isTableTab(current) ||
    !sameDb(current.console.db, tab.console.db) ||
    key !== tableScriptKey(current.console.db, current.table.schema, current.table.table) ||
    current.table !== tab.table
  )
    return;
  loadedTables.add(tabId);
  if (useLive.getState().consoles[tabId]?.run.kind !== "Finished") setTablePage(tabId, tab.table.page);
}

// The store updates before the IPC so a second change made meanwhile builds on this one.
// Writes run in order, including every access change that must revoke an older turn.
let settingsWrites: Promise<unknown> = Promise.resolve();

export async function flushSettings(): Promise<void> {
  let pending: Promise<unknown>;
  do {
    pending = settingsWrites;
    await pending;
  } while (pending !== settingsWrites);
}

export async function saveSettings(patch: Partial<Settings>): Promise<void> {
  const prev = ws().settings;
  const next = { ...prev, ...patch };
  ws().setSettings(next);
  const write = settingsWrites.catch(() => {}).then(() => commands.settingsSet(next));
  settingsWrites = write;
  const res = await write;
  if (res.status === "error") notify(settingsErrorText(res.error));
  if (next.tablePageSize === prev.tablePageSize) return;
  for (const tab of Object.values(ws().tabs)) if (isTableTab(tab)) setTablePage(tab.id, 0);
}

export async function lastTablePage(tabId: TabId): Promise<void> {
  const tab = ws().tabs[tabId];
  if (!isTableTab(tab) || !isBrowsing(tab) || isBusy(useLive.getState().consoles[tabId]) || queuedPages.get(tabId)?.pendingNativeCount) return;
  const { schema, table, query } = tab.table;
  const queue = nextPageIntent(tabId);
  const { intent } = queue;
  const countContext = { tab, text: textOf(tabId), pageSize: ws().settings.tablePageSize, intent };
  if (databaseKindFor(tab.console.db, ws().configs) === "SqlServer") queue.pendingNativeCount = intent;
  try {
    const res = await commands.exactRowCount(tabId, tab.console.db, schema, table, query);
    const current = queuedPages.get(tabId);
    if (current?.pendingNativeCount === intent) delete current.pendingNativeCount;
    if (!isCurrentCount(countContext)) return;
    if (res.status === "error") {
      notify(res.error.kind === "NotConnected" ? "Connect to jump to the last page." : res.error.message);
      return;
    }
    await runTab(tabId, { page: Math.max(0, Math.ceil(res.data / countContext.pageSize) - 1), exactRowCount: res.data, countContext, intent });
  } finally {
    const current = queuedPages.get(tabId);
    if (current?.pendingNativeCount === intent) delete current.pendingNativeCount;
    runQueuedPages(useLive.getState());
  }
}

export function setTablePage(tabId: TabId, page: number, exactRowCount?: number): void {
  const { intent } = nextPageIntent(tabId);
  void runTab(tabId, { page, exactRowCount, intent });
}

export function updateTableQuery(tabId: TabId, update: (q: TableQuery) => TableQuery): void {
  const tab = ws().tabs[tabId];
  if (!isTableTab(tab)) return;
  ws().setTableQuery(tabId, update(tab.table.query));
  setTablePage(tabId, 0);
}

function submitTarget(tabId: TabId, edits: TableEdits): EditTable | null {
  const tab = ws().tabs[tabId];
  const db = tabTarget(tab);
  const run = useLive.getState().consoles[tabId]?.run;
  if (!run || !edits.table) return null;
  const target = editTarget({ run, view: viewFor(useCatalog.getState().views, db), db, edits });
  return target.kind === "Table" && sameTable(target.table, edits.table) ? target.table : null;
}

export async function submitEdits(tabId: TabId): Promise<void> {
  await stagingSettled(tabId);
  const tab = ws().tabs[tabId];
  const edits = useTableEdits.getState().byTab[tabId];
  if (!isSqlTab(tab) || !edits || pendingCount(edits) === 0) return;
  const table = submitTarget(tabId, edits);
  if (!table) {
    if (edits.table) notify(`These edits are to ${edits.table.schema}.${edits.table.table}. Show that table's rows to submit them.`);
    return;
  }
  const store = useTableEdits.getState();
  if (!store.beginSubmit(tabId)) return;
  try {
    await applyEdits(tab, table, edits);
  } finally {
    store.endSubmit(tabId);
  }
}

async function editsConfirmed(tab: SqlTab, table: EditTable, edits: TableEdits, asked: WriteConfirmation): Promise<boolean> {
  const updates = Object.keys(edits.updates).filter((k) => !(k in edits.deletes)).length;
  const parts = [
    edits.inserts.length > 0 && plural(edits.inserts.length, "insert"),
    updates > 0 && plural(updates, "update"),
    Object.keys(edits.deletes).length > 0 && plural(Object.keys(edits.deletes).length, "delete"),
  ].filter((p): p is string => p !== false);
  const what = parts.length > 1 ? `${parts.slice(0, -1).join(", ")} and ${parts.at(-1)}` : parts[0];
  const ok = await confirm({
    title: `Apply ${plural(asked.sends.count, "change")} on Production?`,
    body: [`This sends ${what} to ${table.schema}.${table.table} on ${asked.connection} / ${asked.database}.`, asked.holds.count > 0 && heldWrites(asked)]
      .filter(Boolean)
      .join(" "),
    // SQL Server shows the batch of each change Submit sends. PostgreSQL shows only the writes the transaction holds.
    ...(asked.unit === "Batch" ? shownWrites(asked) : { statements: asked.holds.statements }),
    confirmLabel: "Apply changes",
  });
  const now = ws().tabs[tab.id];
  return ok && now?.console === tab.console && useTableEdits.getState().byTab[tab.id] === edits;
}

export async function revertEdits(tabId: TabId): Promise<void> {
  const edits = useTableEdits.getState().byTab[tabId];
  const n = edits ? pendingCount(edits) : 0;
  if (n === 0) return;
  const ok = await confirm({
    title: `Revert ${plural(n, "change")}?`,
    body: "The staged changes are discarded. Nothing has been sent to the database.",
    confirmLabel: "Revert",
  });
  if (ok && useTableEdits.getState().byTab[tabId] === edits) useTableEdits.getState().clear(tabId);
}

/** Drops the staged edits of the rows another session changed, and reloads the page to show their current values. */
export async function dropChangedRows(tabId: TabId): Promise<void> {
  const edits = useTableEdits.getState().byTab[tabId];
  const n = Object.keys(edits?.stale ?? {}).length;
  if (n === 0) return;
  const ok = await confirm({
    title: n === 1 ? "Drop the changed row's edits?" : `Drop the edits of ${n} changed rows?`,
    body:
      n === 1
        ? "Another session changed this row after the page read it. Its staged edits are discarded and the page reloads, so you can edit its current values. Other staged changes stay."
        : "Another session changed these rows after the page read them. Their staged edits are discarded and the page reloads, so you can edit their current values. Other staged changes stay.",
    confirmLabel: "Drop edits",
  });
  if (!ok || !edits?.table || useTableEdits.getState().byTab[tabId] !== edits || !useTableEdits.getState().edit(tabId, edits.table, dropStale)) return;
  reloadRows(tabId);
}

function reloadRows(tabId: TabId): void {
  const tab = ws().tabs[tabId];
  if (!isSqlTab(tab)) return;
  if (isBrowsing(tab)) return setTablePage(tabId, tab.table.page);
  const last = scripts.get(tabId);
  const run = useLive.getState().consoles[tabId]?.run;
  if (!last || run?.kind !== "Finished" || run.runId !== last.runId) return;
  void sendRun(tab, last.request, null, () => ws().tabs[tabId]?.console === tab.console).then((result) => {
    if (result.kind === "refused") notify(runErrorText(result.error));
  });
}

async function applyEdits(tab: SqlTab, table: EditTable, edits: TableEdits): Promise<void> {
  const tabId = tab.id;
  if (!(await ensureConsole(tab))) return;
  const count = pendingCount(edits);
  const support = useEditSupport.getState().byTab[tabId]?.support;
  const rowCheck = support?.kind === "Editable" ? support.rowCheck : null;
  const { changes, rowOf } = toChanges(edits, table.schema, table.table, rowCheck);
  let res = await commands.tableApply(tabId, changes, null);
  while (res.status === "error" && res.error.kind === "ConfirmWrites") {
    if (!(await editsConfirmed(tab, table, edits, res.error.confirmation))) return;
    res = await commands.tableApply(tabId, changes, res.error.confirmation.digest);
  }
  if (res.status === "error") {
    const error = res.error;
    if (error.kind === "Refused" || error.kind === "TableChanged") forgetEditSupport(tabId);
    const failedAt = "change" in error ? rowOf(error.change) : null;
    const gone = error.kind === "RowMismatch" && error.rows === 0;
    const stale = rowCheck !== null && (error.kind === "RowChanged" || gone) && failedAt !== null && "key" in failedAt ? failedAt.key : null;
    useTableEdits.setState((s) => ({ byTab: { ...s.byTab, [tabId]: { ...(stale === null ? edits : markStale(edits, stale)), failedAt } } }));
    notify(stale !== null && error.kind === "RowMismatch" ? changedRowText(error.change, true) : applyErrorText(error));
    return;
  }
  useTableEdits.getState().clear(tabId);
  notify(res.data.committed ? `Saved ${plural(count, "change")}.` : `${plural(count, "change")} wait in the open transaction. Commit to keep them.`);
  reloadRows(tabId);
}

export function forgetTab(tabId: TabId) {
  runIntents.delete(tabId);
  sent.delete(tabId);
  scripts.delete(tabId);
  queuedPages.delete(tabId);
  loadedTables.delete(tabId);
  dropRowCaches(tabId);
  dropEditor(tabId);
  useTableEdits.getState().clear(tabId);
  forgetEditSupport(tabId);
  forgetMapView(tabId);
  ws().closeTab(tabId);
  useLive.getState().forgetTab(tabId);
}

// The Finished event can arrive before or after consoleRun returns, so both paths call this.
function showRunErrors(s: ReturnType<typeof useLive.getState>) {
  for (const [tabId, req] of sent) {
    const run = s.consoles[tabId]?.run;
    if (run?.kind !== "Finished" || run.runId !== req.runId) continue;
    sent.delete(tabId);
    if (textOf(tabId) !== req.text) continue;
    const failed = run.statements.find((st) => st.status.kind === "Failed");
    if (failed?.status.kind !== "Failed") continue;
    const { position, message } = failed.status.error;
    if (position === null) continue;
    const word = /^[\w."$]+/.exec(req.text.slice(position))?.[0].length ?? 1;
    const from = Math.min(position, req.text.length);
    showDiagnostics(tabId, [{ from, to: Math.min(from + word, req.text.length), severity: "error", message }]);
  }
}

const docListeners = new Set<() => void>();
export function onEditorDocChanged(listener: () => void): () => void {
  docListeners.add(listener);
  return () => docListeners.delete(listener);
}

let markTimer: ReturnType<typeof setTimeout> | undefined;
let marking = false;
let markAgain = false;

function refreshRunMark(): void {
  clearTimeout(markTimer);
  markTimer = setTimeout(() => void markRunTarget(), 30);
}

// One outline request at a time; changes made while it is out run one more pass when it returns.
async function markRunTarget(): Promise<void> {
  if (marking) {
    markAgain = true;
    return;
  }
  marking = true;
  try {
    do {
      markAgain = false;
      await markOnce();
    } while (markAgain);
  } finally {
    marking = false;
  }
}

async function markOnce(): Promise<void> {
  const tab = activeQueryTab(ws());
  if (!tab) return;
  const id = tab.id;
  const state = editorStateOf(id);
  const sel = state.selection.main;
  if (isBrowsing(tab) || !sel.empty) return showRunTarget(id, null);
  const target = textTarget(tab);
  const outline = await commands.scriptOutline(docText(state.doc), sel.head, target.databaseKind);
  const now = editorStateOf(id);
  // A stale reply is dropped: the change that made it stale already scheduled a newer pass.
  if (activeId(ws()) !== id || !sameTextTarget(id, target) || now.doc !== state.doc || !now.selection.main.empty || now.selection.main.head !== sel.head)
    return;
  showRunTarget(id, outline.atCursor === null ? null : (outline.statements[outline.atCursor] ?? null));
}

function runQueuedPages(s: ReturnType<typeof useLive.getState>, previous?: ReturnType<typeof useLive.getState>) {
  for (const [tabId, queue] of queuedPages) {
    const console = s.consoles[tabId];
    if (!ws().tabs[tabId] || !console || (previous?.consoles[tabId]?.session.kind === "Open" && console.session.kind !== "Open")) {
      queuedPages.delete(tabId);
      continue;
    }
    if (isBusy(console) || queue.pendingNativeCount || !queue.target) continue;
    const target = queue.target;
    delete queue.target;
    if (console.session.kind !== "Open") continue;
    void runTab(tabId, target);
  }
}

export function installRunBehavior(): void {
  onBuffersChanged(cancelStaleParams);
  useLive.subscribe(showRunErrors);
  useLive.subscribe(runQueuedPages);
  useWorkspace.subscribe((s, prev) => {
    const active = activeId(s);
    const before = activeId(prev);
    if (active !== before && before) {
      const previous = s.tabs[before];
      if (previous && !isBrowsing(previous)) runIntents.delete(before);
    }
    for (const id of Object.keys(prev.tabs)) if (!s.tabs[id]) runIntents.delete(id);
    cancelStaleParams();
    const tab = activeTab(s);
    const was = activeTab(prev);
    if (
      active !== before ||
      !sameDb(tabTarget(tab), tabTarget(was)) ||
      databaseKindFor(tabTarget(tab), s.configs) !== databaseKindFor(tabTarget(was), prev.configs)
    ) {
      closeChooser();
      if (active) showRunTarget(active, null);
      refreshRunMark();
    }
  });
  installEditorBehavior([
    installCellReferences(),
    cellNavigation,
    Prec.highest(
      keymap.of([
        { key: "Mod-Enter", run: () => (void runOrChoose(), true) },
        { key: "Mod-Shift-Enter", run: () => (void runOrChoose(true), true) },
        { key: "Mod-Alt-Enter", run: () => (explainActive("Explain"), true) },
        { key: "Mod-Alt-Shift-Enter", run: () => (explainActive("ExplainAnalyze"), true) },
        { key: "Mod-Alt-l", run: () => (void formatActive(), true) },
        { key: "Escape", run: () => cancelActive() },
      ]),
    ),
    EditorView.updateListener.of((u) => {
      if (u.docChanged) for (const l of docListeners) l();
      if (u.docChanged || u.selectionSet) {
        const tab = activeTab(ws());
        if (tab && !isBrowsing(tab)) runIntents.delete(tab.id);
        cancelStaleParams();
        ws().setCursor(cursorOf(u.state));
        refreshRunMark();
      }
      if (u.docChanged) refreshReferences();
    }),
  ]);
}
