use super::{ColumnInfo, ConnectError, DatabaseRef, QueryError, WriteConfirmation};
use serde::{Deserialize, Serialize};
use specta::Type;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct ImportSourceId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImportTarget {
    pub db: DatabaseRef,
    pub schema: String,
    pub table: String,
    pub oid: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImportRequest {
    pub source: ImportSourceId,
    pub header: bool,
    pub mapping: Vec<Option<String>>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
    pub source: ImportSourceId,
    pub target: ImportTarget,
    pub bytes: u64,
    pub rows: u64,
    pub fields: Vec<String>,
    pub columns: Vec<ColumnInfo>,
    pub mapping: Vec<Option<String>>,
    pub sample: Vec<Vec<Option<String>>>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImportProgress {
    pub source: ImportSourceId,
    pub target: ImportTarget,
    pub bytes: u64,
    pub total_bytes: u64,
    pub rows: u64,
    pub total_rows: u64,
    pub finishing: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImportSummary {
    pub backend_pid: i32,
    pub rows: u64,
    pub committed: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum ImportError {
    NotConfigured,
    Unsupported,
    Busy,
    Gone,
    TargetChanged,
    TransactionAborted,
    Cancelled,
    Io { message: String },
    Csv { line: u64, record: u64, message: String },
    Mapping { message: String },
    Connect { error: ConnectError },
    Query { error: QueryError },
    OutcomeUnknown { error: QueryError },
    ConfirmWrites { confirmation: WriteConfirmation },
}
