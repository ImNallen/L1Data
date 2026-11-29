use super::{ConnectionId, DatabaseKind};
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub database_kind: DatabaseKind,
    pub id: i64,
    pub at_ms: i64,
    pub connection_id: ConnectionId,
    pub connection_name: String,
    pub database: String,
    pub sql: String,
    pub elapsed_ms: u32,
    pub outcome: HistoryOutcome,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum HistoryOutcome {
    Rows { rows: u64 },
    Command { tag: String },
    Error { message: String },
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum HistoryFilter {
    All,
    Failed,
    Writes,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HistoryBrowseQuery {
    pub text: Option<String>,
    pub filter: HistoryFilter,
    pub before_id: Option<i64>,
    pub limit: u16,
    pub revision: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HistoryCounts {
    pub all: u32,
    pub failed: u32,
    pub writes: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HistoryRun {
    pub id: i64,
    pub at_ms: i64,
    pub connection_name: String,
    pub elapsed_ms: u32,
    pub outcome: HistoryOutcome,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HistoryGroupSummary {
    pub database_kind: DatabaseKind,
    pub id: i64,
    pub latest_id: i64,
    pub latest_at_ms: i64,
    pub connection_id: ConnectionId,
    pub database: String,
    pub title: String,
    pub excerpt: String,
    pub run_count: u32,
    pub failed_count: u32,
    pub is_write: bool,
    pub representative: HistoryRun,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HistoryBrowsePage {
    pub groups: Vec<HistoryGroupSummary>,
    pub counts: HistoryCounts,
    pub has_more: bool,
    pub revision: u64,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HistoryGroupQuery {
    pub id: i64,
    pub before_id: Option<i64>,
    pub limit: u16,
    pub revision: u64,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HistoryGroupPage {
    pub database_kind: DatabaseKind,
    pub sql: String,
    pub runs: Vec<HistoryRun>,
    pub has_more: bool,
    pub max_elapsed_ms: u32,
    pub revision: u64,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum HistoryError {
    Stale,
    Unavailable { message: String },
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum HistoryClearError {
    /// Nothing was removed.
    Store { message: String },
}

/// Rowid of `saved_queries`. AUTOINCREMENT, so a deleted id is never reissued and a late click on
/// a deleted entry cannot act on a newer one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct SavedQueryId(pub i64);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SavedQuery {
    pub id: SavedQueryId,
    pub name: String,
    pub sql: String,
    pub database_kind: DatabaseKind,
    /// Derived on read, never stored: the SQL after its leading comments, cut to 180 characters.
    pub excerpt: String,
    pub created_at_ms: i64,
    /// Set at creation and by `saved_query_used`. An edit leaves it alone, so an edit never
    /// reorders the list.
    pub used_at_ms: i64,
}

/// Every readable saved query, most recently used first. `rev` rises with every write that
/// changes a row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SavedQueries {
    pub rev: u64,
    pub items: Vec<SavedQuery>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SavedQueryEdit {
    /// Blank means "name it from the SQL", the default a new query gets.
    pub name: String,
    pub sql: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SaveQueryReply {
    pub id: SavedQueryId,
    /// The same text in the same dialect was already saved. `id` is that entry, and nothing was
    /// written.
    pub already_saved: bool,
    pub queries: SavedQueries,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum SavedQueryError {
    /// The cursor is on no statement, or the selection or the edited SQL is blank.
    NothingToSave,
    TooLong {
        limit_bytes: u32,
    },
    /// An edit of an id that no longer exists. Delete and use never return it.
    NotFound,
    Store {
        message: String,
    },
}
