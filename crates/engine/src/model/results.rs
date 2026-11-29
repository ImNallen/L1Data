use super::{ConnectError, DatabaseKind, DatabaseRef, DocOffset, RunId, TabId};
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ResultRef {
    pub tab_id: TabId,
    pub run_id: RunId,
    pub index: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ResultCell {
    pub row: u32,
    pub col: u16,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type)]
#[serde(tag = "kind")]
pub enum ResultFindDirection {
    First,
    Next { anchor: ResultCell },
    Previous { anchor: ResultCell },
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ResultFindTarget {
    pub cell: ResultCell,
    pub ordinal: u64,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ResultFind {
    pub count: u64,
    pub target: Option<ResultFindTarget>,
    pub row_count: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ResultMeta {
    pub database_kind: DatabaseKind,
    pub r#ref: ResultRef,
    /// The database the rows came from. Column sources are its OIDs, so PK lookups key on this,
    /// not on the tab's current target, which a retarget can change under an old result.
    pub db: DatabaseRef,
    pub columns: Vec<ColumnMeta>,
    /// Rows stored and pageable.
    pub row_count: u32,
    /// Rows the server sent; greater than `row_count` when truncated.
    pub rows_seen: u64,
    pub truncated: Option<TruncateReason>,
    pub elapsed_ms: u32,
    /// What `ExportScope::All` would run for this result. Decided once, when the result was created.
    pub all_rows: AllRows,
    /// A relation or CTE name the statement reads more than once, as written. Its rows may then mix
    /// values from different rows of one table, though every column names that table. `None` on a table page.
    pub repeated_read: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum AllRows {
    /// A table page: every row of the table under the page's filters and order.
    Table,
    /// A read statement, run again exactly as the run sent it.
    Statement,
    /// A PostgreSQL read that calls functions or operators L1 Data cannot vouch for. `READ ONLY` stops
    /// writes, but not a call that acts outside the transaction, so the user confirms before it runs again.
    Confirm { calls: Vec<String> },
    /// The statement may write, change the transaction, or reach another server, so it never runs twice.
    Refused { reason: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum TruncateReason {
    RowLimit,
    ByteLimit,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ColumnMeta {
    pub name: String,
    pub r#type: SqlTypeRef,
    pub source: Option<ColumnSource>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SqlTypeRef {
    /// `"bigint"`, `"integer[]"`, `"order_status"`.
    pub display: String,
    pub category: TypeCategory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum TypeCategory {
    /// int2, int4, int8, oid.
    Integer,
    /// numeric, real, double precision, money.
    Numeric,
    Text,
    Bool,
    Temporal,
    Json,
    Binary,
    Uuid,
    Network,
    Array,
    Enum,
    Composite,
    Range,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ColumnSource {
    pub table_oid: u32,
    pub attnum: i16,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RowPage {
    pub start: u32,
    pub rows: Vec<Vec<Option<String>>>,
    pub cut: Vec<(u32, u16)>,
}

/// Inclusive indexes into the stored rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RowSpan {
    pub start: u32,
    pub end: u32,
}

/// Inclusive indexes into the stored columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ColSpan {
    pub start: u16,
    pub end: u16,
}

/// `count` includes NULL. `non_null` counts every `Some`, including `""`.
/// `Numeric` is present only when sum, avg, min, and max all exist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum CellAggregate {
    Counts { count: u64, non_null: u64 },
    Numeric { count: u64, non_null: u64, sum: String, avg: String, min: String, max: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChartSeries {
    /// One label per point: the x column's text as the grid shows it (NULL is None),
    /// or the 1-based row number when no x column was given.
    pub labels: Vec<Option<String>>,
    /// The y column per point. None for NULL, or for text that is not a finite number.
    pub values: Vec<Option<f64>>,
    /// True when the result stores more rows than were read.
    pub capped: bool,
}

/// The chart point to open the rows behind. `Probe` asks only whether the result allows it.
#[derive(Debug, Clone, Deserialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum DrillPoint {
    Probe,
    /// A stored row of the result, which is the chart's point at that index. `title` names the
    /// result's tab in the comment the SQL starts with.
    Row {
        row: u32,
        title: String,
    },
}

/// The SQL behind a chart point, with the database and schema the result was read from. The new cell
/// runs there, not wherever the chart's cell points now.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DrillQuery {
    /// Empty for a probe.
    pub sql: String,
    pub db: DatabaseRef,
    pub schema: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum DrillError {
    Gone,
    OutOfRange,
    /// The result's SQL is not a `SELECT` with `FROM` and `GROUP BY`, so a point stands for no group of rows.
    Ungrouped,
    /// The result's SQL cannot be rewritten to read exactly the rows behind a point.
    Unsupported {
        reason: String,
    },
}

/// What one stored column holds. Every stored row is read.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ColumnProfile {
    /// Stored rows read.
    pub rows: u64,
    pub nulls: u64,
    /// Exact count of distinct non-null texts.
    pub distinct: u64,
    pub summary: ProfileSummary,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(tag = "kind")]
pub enum ProfileSummary {
    /// An integer or numeric column, not `money` or `smallmoney`, whose every non-null text parses.
    /// `min`, `mean`, and `max` are exact decimal text, as the selection totals print them.
    /// The histogram spans the finite values only, and is empty when there are none.
    Numeric { min: String, mean: String, max: String, histogram: Vec<HistogramBin> },
    /// Every other column: at most five of the most frequent non-null values, cut like a page cell.
    Values { top: Vec<ValueCount> },
}

/// Values from `lo` up to `hi`. The last bin also holds `hi`.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct HistogramBin {
    pub lo: f64,
    pub hi: f64,
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct ValueCount {
    pub value: String,
    pub count: u64,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct QueryError {
    pub severity: String,
    pub sqlstate: Option<String>,
    pub message: String,
    pub detail: Option<String>,
    pub hint: Option<String>,
    pub context: Option<String>,
    pub position: Option<DocOffset>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum ExportFormat {
    /// RFC 4180 with CRLF and a header row, NULL as an empty field, as `COPY … CSV` writes it.
    Csv,
    /// An array of objects keyed by column name, one per line. Values are typed by `TypeCategory`.
    Json,
    /// A GitHub table.
    Markdown,
    /// One `INSERT` per row, quoted for the result's dialect.
    SqlInsert,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Type)]
pub enum ExportScope {
    /// The rows the engine holds for the result, capped by the row and size limits.
    Loaded,
    /// Every row: the result's source runs again on its tab's session and streams to the file.
    All,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ExportSummary {
    pub rows: u64,
    pub bytes: u64,
    /// The loaded rows stopped at the row or size limit. Always false for `All`.
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind")]
pub enum ResultError {
    Gone,
    OutOfRange,
    NotAPlan { what: String },
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub statements: Vec<StatementPlan>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StatementPlan {
    pub planning_time_ms: Option<f64>,
    pub execution_time_ms: Option<f64>,
    /// Empty when the server sent no statement text. PostgreSQL plans leave it empty.
    pub statement_text: String,
    pub root: PlanNode,
    pub properties: Vec<PlanProperty>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PlanNode {
    pub operation: String,
    pub detail: String,
    pub startup_cost: f64,
    pub total_cost: f64,
    pub plan_rows: f64,
    pub actual_rows: Option<f64>,
    pub loops: Option<f64>,
    pub total_time_ms: Option<f64>,
    pub self_time_ms: Option<f64>,
    pub diverges: bool,
    pub buffers: Option<PlanBuffers>,
    pub properties: Vec<PlanProperty>,
    pub children: Vec<PlanNode>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PlanProperty {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PlanBuffers {
    pub shared_hit: i64,
    pub shared_read: i64,
    pub shared_dirtied: i64,
    pub shared_written: i64,
    pub local_hit: i64,
    pub local_read: i64,
    pub local_dirtied: i64,
    pub local_written: i64,
    pub temp_read: i64,
    pub temp_written: i64,
}

/// Every variant leaves the file at the chosen path as it was.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum ExportError {
    /// A newer run replaced the result, or its tab closed.
    Gone,
    /// The file could not be created, written, synced, or moved into place.
    Io {
        message: String,
    },
    /// `All` for a result whose `allRows` is `Refused`.
    NotRerunnable,
    /// The tab's session is held by a run, a count, a transaction command, an edit, or another export.
    Busy,
    /// The tab now targets another connection or database than the one the rows came from.
    TargetChanged,
    /// The tab's transaction failed; only a rollback runs until it ends.
    TransactionAborted,
    Connect {
        error: ConnectError,
    },
    /// The source failed on the server when it ran again.
    Query {
        error: QueryError,
    },
    /// The source returned other columns, or fewer result sets, than when it first ran.
    ShapeChanged,
    /// Esc stopped the export before the file was in place.
    Cancelled,
}
