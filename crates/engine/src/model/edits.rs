use super::{ConnectError, QueryError, WriteConfirmation};
use serde::{Deserialize, Serialize};
use specta::Type;

/// Staged edits to one table, applied together by `table_apply`. Rows to update or delete are found by primary key.
#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TableChanges {
    pub schema: String,
    pub table: String,
    /// Columns left out take their default.
    pub inserts: Vec<Vec<CellWrite>>,
    pub updates: Vec<RowUpdate>,
    pub deletes: Vec<RowDelete>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CellWrite {
    pub column: String,
    /// Postgres text input for the column's type; `None` is NULL.
    pub value: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RowUpdate {
    pub key: Vec<CellWrite>,
    pub set: Vec<CellWrite>,
    /// SQL Server: the row as the page showed it, which must still match. With `RowCheck::Rowversion`, the
    /// rowversion cell; with `RowCheck::Values`, the stored value of each `set` column. PostgreSQL sends none.
    pub expect: Vec<CellWrite>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RowDelete {
    pub key: Vec<CellWrite>,
    /// SQL Server with `RowCheck::Rowversion`: the rowversion cell. Otherwise empty, and the row matches by key.
    pub expect: Vec<CellWrite>,
}

/// Whether a SQL Server table tab's grid can stage edits, from the check `table_apply` repeats inside its
/// transaction.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum EditSupport {
    Refused {
        reason: EditRefusal,
    },
    Editable {
        row_check: RowCheck,
        /// One per table column, in column order.
        columns: Vec<ColumnEdit>,
        /// `Some` disables Delete rows, with this reason.
        delete: Option<EditRefusal>,
    },
}

/// How Submit proves that a row to update or delete is still the row the page showed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum RowCheck {
    Rowversion { column: String },
    Values,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ColumnEdit {
    pub name: String,
    pub read_only: Option<ReadOnlyReason>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum ReadOnlyReason {
    Identity,
    Computed,
    Rowversion,
    GeneratedAlways,
    ColumnSet,
    Masked,
    SqlVariant,
    /// `text`, `ntext`, or `image`.
    LegacyLob,
    /// Changing it runs a foreign key's update action into a table that fails the edit checks.
    Cascade {
        foreign_key: String,
        table: String,
        cause: Box<EditRefusal>,
    },
}

/// Why SQL Server server code could run during an edit, or why the edit cannot prove it cannot.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum EditRefusal {
    NeedsSqlServer2022,
    Permission {
        missing: String,
    },
    /// A `DENY VIEW DEFINITION` or `DENY CONTROL` could hide a trigger or policy from the check.
    HiddenMetadata,
    NoPrimaryKey,
    MaskedKey {
        column: String,
    },
    TableKind {
        table: String,
        table_kind: TableKind,
    },
    Trigger {
        table: String,
        trigger: String,
    },
    SecurityPolicy {
        table: String,
        policy: String,
    },
    IndexedView {
        table: String,
        view: String,
    },
    IgnoreDupKey {
        table: String,
        index: String,
    },
    Function {
        table: String,
        object: String,
    },
    ColumnType {
        table: String,
        column: String,
        issue: ColumnTypeIssue,
    },
    /// More than 64 tables in the cascade closure.
    CascadeTooWide,
    Cascade {
        foreign_key: String,
        table: String,
        cause: Box<EditRefusal>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum TableKind {
    MemoryOptimized,
    Temporal,
    Graph,
    Ledger,
    FileTable,
    External,
    Replicated,
    Stretch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum ColumnTypeIssue {
    Clr,
    Alias,
    Encrypted,
    BoundRule,
    BoundDefault,
    Unsupported { type_name: String },
}

/// A tab session state in which a SQL Server Submit could not keep its promise, refused before `BEGIN`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum SessionRefusal {
    OpenTransaction,
    ImplicitTransactions,
    LimitedTextSize,
    /// A setting such as `SHOWPLAN`, `NOEXEC`, `FMTONLY`, `PARSEONLY`, or `STATISTICS XML` or `PROFILE` changes what
    /// the session's batches return.
    ResultShape,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum ChangeKind {
    Insert,
    Update,
    Delete,
}

/// Points at one entry of `TableChanges`, by its list and index there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRef {
    pub kind: ChangeKind,
    pub index: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ApplySummary {
    /// False when the changes wait in the tab's open transaction (manual mode) for Commit.
    pub committed: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum ApplyError {
    Busy,
    NotConfigured,
    Unsupported {
        what: String,
    },
    Connect {
        error: ConnectError,
    },
    /// The tab's transaction already failed; roll it back first.
    TransactionAborted,
    /// Updates and deletes need the table's full primary key.
    NoPrimaryKey,
    Failed {
        change: ChangeRef,
        error: QueryError,
    },
    /// An update or delete matched `rows` rows instead of one, so the row changed underneath.
    RowMismatch {
        change: ChangeRef,
        rows: u64,
    },
    /// Opening or committing the transaction failed.
    Transaction {
        error: QueryError,
    },
    OutcomeUnknown {
        error: QueryError,
    },
    ConfirmWrites {
        confirmation: WriteConfirmation,
    },
    /// SQL Server: server code could run during the edit. Nothing was applied.
    Refused {
        reason: EditRefusal,
    },
    /// SQL Server: a row to update or delete no longer holds what the page showed. Nothing was applied.
    RowChanged {
        change: ChangeRef,
    },
    /// SQL Server: a double-byte code page could show two stored values alike, so this original cannot be compared.
    Unverifiable {
        change: ChangeRef,
        column: String,
    },
    /// The table's columns changed since the page read them. Nothing was applied.
    TableChanged,
    /// SQL Server: another session held a lock past the edit's lock timeout, or chose the edit as a deadlock victim.
    /// Nothing was applied.
    Locked,
    Session {
        reason: SessionRefusal,
    },
    /// Cancel stopped the edit, and nothing was applied.
    Cancelled,
}
