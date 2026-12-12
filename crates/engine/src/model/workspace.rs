use super::{
    ChatId, ConnectionId, DatabaseRef, MetaPair, NotebookId, ParamValue, SavedChart, TabId, TableQuery, TxnMode,
};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::HashMap;

/// Owned by the frontend, stored verbatim by the engine (single writer: the UI).
#[derive(Debug, Clone, Default, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    /// Every cell of every notebook, so a build from before notebooks still opens them all.
    pub tabs: Vec<TabSnapshot>,
    /// The shown notebook's active cell, kept so a build from before notebooks still opens it.
    pub active: Option<TabId>,
    pub layout: Layout,
    pub notebooks: Vec<NotebookSnapshot>,
    /// `None` shows the start commands.
    pub shown: Option<NotebookId>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum WorkspaceError {
    /// The next launch restores the workspace last saved.
    Store { message: String },
}

// Hand-written so a workspace from before notebooks loads with none, and a notebook or a `shown` that a later build
// wrote and this build cannot read is dropped instead of failing the workspace, which `boot()` would replace with an
// empty one. The frontend puts the cells no notebook claims into the notebook for their database.
// `#[serde(default)]` would cover the missing fields, but specta would then mark them optional in the TS bindings.
impl<'de> Deserialize<'de> for Workspace {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Saved {
            tabs: Vec<TabSnapshot>,
            active: Option<TabId>,
            layout: Layout,
            #[serde(default)]
            notebooks: Vec<serde_json::Value>,
            #[serde(default)]
            shown: serde_json::Value,
        }
        let Saved { tabs, active, layout, notebooks, shown } = Saved::deserialize(d)?;
        let notebooks = notebooks
            .into_iter()
            .filter_map(|n| {
                serde_json::from_value(n)
                    .inspect_err(|e| eprintln!("dropped a notebook this build cannot read: {e}"))
                    .ok()
            })
            .collect();
        let shown = serde_json::from_value(shown)
            .inspect_err(|e| eprintln!("dropped a shown notebook this build cannot read: {e}"))
            .unwrap_or(None);
        Ok(Self { tabs, active, layout, notebooks, shown })
    }
}

/// One of a database's notebooks. Every cell in it is on `db`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NotebookSnapshot {
    pub id: NotebookId,
    pub title: String,
    /// `None` holds the cells that have no connection.
    pub db: Option<DatabaseRef>,
    /// The notebook's cells in order. Each id is a `TabSnapshot` in `Workspace.tabs`.
    pub cells: Vec<TabId>,
    pub active: Option<TabId>,
    /// When the notebook was last shown, in Unix milliseconds. Choosing a database shows its most recent notebook.
    pub shown_at_ms: u64,
    /// The notebook's parameter values, one per name, in order. A file notebook keeps them here too, so values not yet
    /// saved to the file outlive a restart.
    pub params: Vec<ParamValue>,
    /// `None` for a notebook not saved to a file.
    pub file: Option<NotebookFileSnapshot>,
}

// Hand-written so a notebook saved before `shown_at_ms` loads as never shown, and one saved before `file` or `params`
// loads with none. `#[serde(default)]` would mark the fields optional in the TS bindings. A build from before `file`
// ignores it, so it opens the cells and loses only the binding. A build from before `params` loses only the values.
impl<'de> Deserialize<'de> for NotebookSnapshot {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Saved {
            id: NotebookId,
            title: String,
            db: Option<DatabaseRef>,
            cells: Vec<TabId>,
            active: Option<TabId>,
            #[serde(default)]
            shown_at_ms: u64,
            /// Each parsed on its own, so a value a later build wrote drops only itself.
            #[serde(default)]
            params: Vec<serde_json::Value>,
            /// Parsed on its own, so a `file` a later build wrote drops the binding and keeps the notebook.
            #[serde(default)]
            file: Option<serde_json::Value>,
        }
        let Saved { id, title, db, cells, active, shown_at_ms, params: saved, file } = Saved::deserialize(d)?;
        let mut params: Vec<ParamValue> = Vec::with_capacity(saved.len());
        for value in saved {
            match serde_json::from_value::<ParamValue>(value) {
                Ok(p) if params.iter().any(|q| q.name == p.name) => {
                    eprintln!("dropped a repeated notebook parameter {}", p.name)
                }
                Ok(p) => params.push(p),
                Err(e) => eprintln!("dropped a notebook parameter this build cannot read: {e}"),
            }
        }
        let file = file.and_then(|f| {
            serde_json::from_value(f)
                .inspect_err(|e| eprintln!("dropped a notebook's file binding this build cannot read: {e}"))
                .ok()
        });
        Ok(Self { id, title, db, cells, active, shown_at_ms, params, file })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NotebookFileSnapshot {
    pub binding: FileBinding,
    /// The cells differed from the file when this snapshot was taken.
    pub dirty: bool,
    /// The file holds plain SQL, with no header and no cell marker.
    pub plain: bool,
    pub unknown: UnknownKeys,
}

/// Keys the file holds that this build does not read, written back on the next save.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UnknownKeys {
    pub header: Vec<MetaPair>,
    pub cells: HashMap<TabId, Vec<MetaPair>>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TabSnapshot {
    pub id: TabId,
    pub title: String,
    /// `None` only in workspaces written before table tabs saved their text; the frontend seeds the browse query.
    pub text: Option<String>,
    pub console: ConsoleConfigSnapshot,
    pub table: Option<TableSnapshot>,
    /// Read only from workspaces saved while a file belonged to one tab, which the frontend moves into a notebook of
    /// its own. This build writes `None`: a file belongs to a notebook.
    pub file: Option<FileSnapshot>,
    /// The notebook shows only the cell's header. Kept with the workspace, never in a notebook file.
    pub collapsed: bool,
    /// `Some` for a schema map cell, which draws `console.schema` of its database and holds no SQL, so its `text` is empty.
    pub map: Option<MapCell>,
    pub charts: Vec<SavedChart>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MapCell {
    pub columns: MapColumns,
}

impl MapCell {
    fn lenient(value: serde_json::Value) -> Self {
        serde_json::from_value(value)
            .inspect_err(|e| eprintln!("reset a map cell's settings this build cannot read: {e}"))
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum MapColumns {
    #[default]
    All,
    /// Only the primary and foreign key columns.
    Keys,
}

/// The table a tab opened from the sidebar browses, in the tab's console database.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TableSnapshot {
    pub schema: String,
    pub table: String,
    pub page: u32,
    pub query: TableQuery,
}

// Hand-written so workspaces saved while tabs were a `Sql` or `Table` enum still load. `Legacy` is tagged by
// `kind` and tried first, so `Current` must never gain a field named `kind`.
impl<'de> Deserialize<'de> for TabSnapshot {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(tag = "kind", rename_all_fields = "camelCase")]
        enum Legacy {
            Sql {
                id: TabId,
                title: String,
                text: String,
                console: ConsoleConfigSnapshot,
            },
            Table {
                id: TabId,
                connection_id: ConnectionId,
                database: Option<String>,
                schema: String,
                table: String,
                page: u32,
                #[serde(default)]
                query: TableQuery,
            },
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Current {
            id: TabId,
            title: String,
            text: Option<String>,
            console: ConsoleConfigSnapshot,
            table: Option<TableSnapshot>,
            /// Parsed on its own, so a `file` a later build wrote drops the binding and keeps the tab. A tab that
            /// failed to parse would fail the workspace, which `boot()` replaces with an empty one.
            file: Option<serde_json::Value>,
            #[serde(default)]
            collapsed: bool,
            map: Option<serde_json::Value>,
            charts: Option<serde_json::Value>,
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Saved {
            Legacy(Legacy),
            Current(Current),
        }
        Ok(match Saved::deserialize(d)? {
            Saved::Current(Current { id, title, text, console, table, file, collapsed, map, charts }) => Self {
                id,
                title,
                text,
                console,
                table,
                file: file.and_then(FileSnapshot::lenient),
                collapsed,
                map: map.map(MapCell::lenient),
                charts: charts.and_then(|c| serde_json::from_value(c).ok()).unwrap_or_default(),
            },
            Saved::Legacy(Legacy::Sql { id, title, text, console }) => Self {
                id,
                title,
                text: Some(text),
                console,
                table: None,
                file: None,
                collapsed: false,
                map: None,
                charts: vec![],
            },
            Saved::Legacy(Legacy::Table { id, connection_id, database, schema, table, page, query }) => Self {
                id,
                title: table.clone(),
                text: None,
                console: ConsoleConfigSnapshot {
                    connection_id: Some(connection_id),
                    database,
                    schema: None,
                    mode: TxnMode::AutoCommit,
                },
                table: Some(TableSnapshot { schema, table, page, query }),
                file: None,
                collapsed: false,
                map: None,
                charts: vec![],
            },
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FileSnapshot {
    pub binding: FileBinding,
    /// The tab's `text` differed from the file when this snapshot was taken.
    pub dirty: bool,
}

impl FileSnapshot {
    fn lenient(value: serde_json::Value) -> Option<Self> {
        serde_json::from_value(value)
            .inspect_err(|e| eprintln!("dropped a tab's file binding this build cannot read: {e}"))
            .ok()
    }
}

/// Made only by the engine (`notebook_open`, `notebook_save`); the frontend stores it whole and hands it back whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FileBinding {
    /// The canonical folder joined with the file's own name: `..` and folder symlinks collapse, a symlink keeps its name.
    pub path: String,
    pub stamp: FileStamp,
    pub format: FileFormat,
}

/// How the file's bytes differ from the LF, BOM-less text the editor holds. A save writes them back, with every
/// line break as CRLF when the file's first break was.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FileFormat {
    pub bom: bool,
    pub crlf: bool,
}

/// Opaque outside `files.rs`, which makes it from the file's bytes; everything else only compares two for
/// equality. A stamp this build does not make never equals a fresh one, so the file reads as changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct FileStamp(pub String);

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConsoleConfigSnapshot {
    pub connection_id: Option<ConnectionId>,
    /// `None` only in workspaces written before tabs carried a database; the frontend resolves it to the
    /// connection's configured database, the only one such a tab could have used.
    pub database: Option<String>,
    pub schema: Option<String>,
    pub mode: TxnMode,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Layout {
    pub sidebar: bool,
    pub results: bool,
    pub right_panel: Option<RightPanel>,
    pub results_height: u16,
    pub sidebar_width: u16,
    /// The share of the sidebar's height, in percent, that the database list takes above the selected database's objects.
    pub sidebar_split: u16,
    pub right_panel_width: u16,
    pub assistant_chat: Option<ChatId>,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            sidebar: true,
            results: true,
            right_panel: Some(RightPanel::Assistant),
            results_height: 320,
            sidebar_width: 280,
            sidebar_split: 50,
            right_panel_width: 341,
            assistant_chat: None,
        }
    }
}

// Hand-written so workspaces saved before the panel sizes or the assistant chat existed still load,
// and a saved Schema or History panel, which older builds offered, opens the assistant.
// `#[serde(default)]` would do it too, but specta would then mark every Layout field optional in the TS bindings.
impl<'de> Deserialize<'de> for Layout {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        enum SavedPanel {
            Assistant,
            Schema,
            History,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Saved {
            sidebar: bool,
            results: bool,
            right_panel: Option<SavedPanel>,
            results_height: u16,
            sidebar_width: Option<u16>,
            sidebar_split: Option<u16>,
            right_panel_width: Option<u16>,
            assistant_chat: Option<ChatId>,
        }
        let s = Saved::deserialize(d)?;
        let default = Self::default();
        Ok(Self {
            sidebar: s.sidebar,
            results: s.results,
            right_panel: s.right_panel.map(|_| RightPanel::Assistant),
            results_height: s.results_height,
            sidebar_width: s.sidebar_width.unwrap_or(default.sidebar_width),
            sidebar_split: s.sidebar_split.unwrap_or(default.sidebar_split),
            right_panel_width: s.right_panel_width.unwrap_or(default.right_panel_width),
            assistant_chat: s.assistant_chat,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum RightPanel {
    Assistant,
}
