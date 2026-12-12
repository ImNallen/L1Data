use super::{
    ConnectError, ConnectionId, DatabaseRef, DocOffset, DocRange, ExportFormat, ImportProgress, QueryError, ResultMeta,
    ResultRef, RunId, TabId,
};
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum TxnMode {
    AutoCommit,
    Manual,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConsoleConfig {
    pub connection_id: ConnectionId,
    /// A change resets the session like a connection change does.
    pub database: String,
    pub schema: Option<String>,
    pub mode: TxnMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
/// `Aborted` permits only rollback. `Open` reports presence without known committability.
pub enum TxnState {
    Idle,
    Active,
    Aborted,
    Open,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum SessionState {
    None,
    Open { backend_pid: i32 },
    Lost { reason: String, transaction: TransactionLoss },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum TransactionLoss {
    None,
    RolledBack,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum ConsoleWork {
    Run,
    Count,
    Transaction,
    Edit,
    Probe,
    /// An `All` export streams the result's source again. Cancellable like a run.
    Export,
    Import,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConsoleState {
    pub txn_depth: Option<u32>,
    pub tab_id: TabId,
    pub rev: u64,
    pub config: ConsoleConfigView,
    pub session: SessionState,
    pub work: Option<ConsoleWork>,
    /// `Some` exactly while `work` is `Some(Export)`: both derive from the one value the session slot holds.
    pub export: Option<ExportProgress>,
    pub import: Option<ImportProgress>,
    pub txn: TxnState,
    pub run: RunState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ExportProgress {
    pub result: ResultRef,
    pub format: ExportFormat,
    /// Rows encoded so far.
    pub rows: u64,
    /// Bytes handed to the file so far.
    pub bytes: u64,
    /// Writing failed while SQL Server is still sending. The export reads to the end so the session and
    /// its transaction survive; the file is not written. Esc stops it at once and resets the session.
    pub write_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConsoleConfigView {
    pub connection_id: ConnectionId,
    pub database: String,
    pub schema: Option<String>,
    pub mode: TxnMode,
}

impl ConsoleConfigView {
    pub fn db(&self) -> DatabaseRef {
        DatabaseRef { connection_id: self.connection_id, database: self.database.clone() }
    }
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum RunState {
    Idle,
    Running { run_id: RunId, started_at_ms: i64, statements: Vec<StatementRun> },
    Finished { run_id: RunId, elapsed_ms: u32, statements: Vec<StatementRun>, outcome: RunOutcome },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum RunOutcome {
    Ok,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StatementRun {
    pub outputs: Vec<RunOutput>,
    pub index: u16,
    pub range: DocRange,
    pub status: StmtStatus,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum StmtStatus {
    Pending,
    Preparing,
    Running,
    Finished,
    Failed {
        error: QueryError,
    },
    Cancelled,
    /// An earlier statement failed or was cancelled.
    Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum PlanFormat {
    Json,
    Xml,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum RunOutput {
    Rows { result: ResultMeta, state: RowsState },
    Command { tag: String, affected_rows: Option<u64>, elapsed_ms: u32 },
    Plan { result: ResultMeta, format: PlanFormat },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum RowsState {
    Streaming,
    Complete,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum TableOrderEdit {
    Inspect,
    Cycle { column: String, additive: bool },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TableSortKey {
    pub column: String,
    pub desc: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TableOrderView {
    pub sql: String,
    pub keys: Option<Vec<TableSortKey>>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TableScript {
    pub text: String,
    /// Browse documents after trimming outer whitespace. Includes the canonical text.
    pub accepted_texts: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum RunMode {
    Run,
    Explain,
    ExplainAnalyze,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Param {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct ParamValue {
    pub name: String,
    pub value: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum RunRequest {
    Script {
        text: String,
        target: RunTarget,
        mode: RunMode,
        /// The notebook's values. The run binds the names its SQL and the cells it reaches use, refuses a used name with
        /// no value, and ignores the rest.
        params: Vec<ParamValue>,
        /// Every cell of the running cell's notebook, which `{{title}}` references resolve against.
        #[serde(default)]
        cells: Vec<CellSource>,
    },
    TablePage {
        schema: String,
        table: String,
        page: u32,
        #[serde(default)]
        query: TableQuery,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TableQuery {
    /// SQL after `ORDER BY`, e.g. `"created_at" DESC`; empty means primary key order.
    pub order_by: String,
    pub filters: Vec<ColumnFilter>,
    /// A boolean SQL expression ANDed with `filters`; empty means none.
    pub r#where: String,
}

// Hand-written so saved tabs missing a field still load. `#[serde(default)]` would do it too, but specta
// would then mark every TableQuery field optional in the TS bindings.
impl<'de> Deserialize<'de> for TableQuery {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Default, Deserialize)]
        #[serde(default, rename_all = "camelCase")]
        struct Stored {
            order_by: String,
            filters: Vec<ColumnFilter>,
            r#where: String,
        }
        let Stored { order_by, filters, r#where } = Stored::deserialize(d)?;
        Ok(TableQuery { order_by, filters, r#where })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ColumnFilter {
    pub column: String,
    pub op: FilterOp,
    /// Compared as a Postgres literal; ignored by `IsNull` and `NotNull`.
    pub value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum FilterOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Contains,
    StartsWith,
    IsNull,
    NotNull,
}

#[derive(Debug, Clone, Copy, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum RunTarget {
    Cursor { offset: DocOffset },
    Selection { from: DocOffset, to: DocOffset },
    All,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RunAccepted {
    pub run_id: RunId,
    pub statements: Vec<DocRange>,
    /// Each cell the run inlined for a reference, directly or through another cell, once, with the text it used.
    pub sources: Vec<CellSource>,
    pub used_params: Vec<String>,
}

/// A notebook cell by title, as `{{title}}` names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CellSource {
    pub name: String,
    pub text: String,
}

/// A `{{name}}` in an editor's text. `range` covers the braces, and `name` is the title between them, trimmed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CellReference {
    pub range: DocRange,
    pub name: String,
}

/// The statements of a script and the one a run at the cursor would pick.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ScriptOutline {
    pub unit_kind: ExecutionUnitKind,
    pub statements: Vec<DocRange>,
    pub at_cursor: Option<u16>,
}

/// What the editor may offer at a cursor, read from the statement under it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum CompletionContext {
    /// Inside a string, a comment, a quoted name, a number, or a parameter.
    None,
    /// After a `{{` that nothing has closed on its line, where a cell title goes.
    Reference {
        /// The start of the title being typed.
        from: DocOffset,
    },
    Complete {
        /// The start of the word being typed, or the cursor when none is.
        from: DocOffset,
        expect: Expect,
        /// The names before a `.` that ends at `from`.
        qualifier: Option<Qualifier>,
        /// The FROM items of the query at the cursor, then those of each enclosing query.
        relations: Vec<ScopeRelation>,
        /// The CTE names in scope, as written.
        ctes: Vec<String>,
        /// The keywords that can come next, upper case, in the order to show them.
        keywords: Vec<String>,
        /// The dialect's built-in functions, when `expect` is `Expression` or `JoinCondition`.
        functions: Vec<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum Expect {
    /// Only `keywords`, which may be empty, as after a relation's alias.
    Keyword,
    /// Right after a relation, where the word typed is most likely its alias, so `keywords` show only on request.
    Alias,
    /// A table, view, or CTE: after `FROM`, `JOIN`, `INTO`, or `UPDATE`.
    Relation,
    /// Columns and functions: a select list, `WHERE`, `ON` once a condition has begun, `SET`.
    Expression,
    /// Right after the `ON` of the join to `relations[target]`.
    JoinCondition { target: u16 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum Qualifier {
    /// The alias or name of `relations[index]`.
    Relation { index: u16 },
    /// Names that match no relation in scope, such as a schema. Unquoted PostgreSQL names are folded to lower case.
    Name { parts: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ScopeRelation {
    /// How the statement refers to it, as written: its alias, else its name. `None` for a subquery without an alias.
    pub reference: Option<String>,
    pub source: RelationSource,
    /// The names a column alias list gives the first columns, as in `orders o(a, b)`, as SQL writes them.
    pub column_aliases: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum RelationSource {
    /// A catalog table or view. Unquoted PostgreSQL names are folded to lower case.
    Table { schema: Option<String>, name: String },
    /// A CTE, a subquery, or a table function: the columns its select list names, as SQL writes them, plus every
    /// column of each `star` table.
    Derived { columns: Vec<String>, star: Vec<TableName> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TableName {
    pub schema: Option<String>,
    pub name: String,
}

/// Replace `from..to` with `insert`: the formatted statements and the original text between them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FormatEdit {
    pub from: DocOffset,
    pub to: DocOffset,
    pub insert: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum ExecutionUnitKind {
    Statement,
    Batch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind")]
pub enum FormatError {
    Unsupported,
    /// No statement at the cursor or in the selection.
    NothingToFormat,
    /// The laid-out text would lex differently from the original, so the engine refused it.
    Unsafe,
}

/// One line of a tab's output log: timestamped history of what the session ran and what the
/// server said. Statement outcomes also live in `ConsoleState.run`; that snapshot is the current
/// status, this log is the history. `run_id` is the run, commit, rollback, or apply that held the
/// session; run ids share one counter, so a later entry never carries a lower id.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OutputEntry {
    pub at_ms: i64,
    pub run_id: RunId,
    pub body: OutputBody,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum OutputBody {
    /// Logged when the statement starts, before its notices and its result line.
    Statement {
        statement: u16,
        text: String,
    },
    Rows {
        statement: u16,
        rows: u64,
        elapsed_ms: u32,
        truncated: bool,
    },
    Command {
        statement: u16,
        tag: String,
        elapsed_ms: u32,
    },
    Notice {
        severity: String,
        message: String,
        detail: Option<String>,
    },
    /// `statement` is `None` for a failure no statement owns, such as `SET search_path`.
    Error {
        statement: Option<u16>,
        error: QueryError,
    },
    Info {
        message: String,
    },
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind")]
pub enum ConfigureError {
    /// Mode or connection change requested while a transaction is open.
    TransactionOpen,
    Busy,
    UnknownConnection,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum RunError {
    Busy,
    NoStatement,
    NotConfigured,
    /// `what` names the construct, e.g. `"COPY FROM STDIN"`.
    Unsupported {
        what: String,
    },
    Connect {
        error: ConnectError,
    },
    /// WHERE or ORDER BY isn't a single expression, e.g. it smuggles in a second statement.
    BadFilter,
    ConfirmWrites {
        confirmation: WriteConfirmation,
    },
    /// A `{{name}}` cannot expand. `message` is one sentence that names the cell.
    Reference {
        message: String,
    },
}

/// Opaque. It names the exact statements a guarded action sends, the connection both as saved and as the tab's
/// session opened it, and the tab's database, schema, mode, and transaction state. The engine makes one when it
/// refuses a write on Production and accepts it back only while all of that is unchanged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct WriteDigest(String);

impl WriteDigest {
    pub(crate) fn new(hex: String) -> Self {
        Self(hex)
    }
}

/// The engine ran nothing. Ask the user, then send the same request again with `digest`.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WriteConfirmation {
    /// The connection's name.
    pub connection: String,
    pub database: String,
    pub unit: ExecutionUnitKind,
    pub sends: WriteList,
    /// The writes that ran before the tab's session counted as Production, in a transaction the engine has not seen
    /// end. Any run on the tab, and Commit, can commit them.
    pub holds: WriteList,
    pub digest: WriteDigest,
    /// True when the saved connection or the opened session is Production.
    pub on_production: bool,
}

#[derive(Debug, Clone, Default, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WriteList {
    pub count: u32,
    /// The first three statements, or SQL Server batches, trimmed and cut at 2,000 characters.
    pub statements: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind")]
pub enum TxnError {
    Busy,
    NoTransaction,
    RolledBack,
    Query(QueryError),
    /// Commit would keep writes that ran before the tab's session counted as Production. Nothing was sent.
    ConfirmWrites {
        confirmation: WriteConfirmation,
    },
}
