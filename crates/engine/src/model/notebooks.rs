use super::{DatabaseKind, FileBinding, FileFormat, FileStamp, MapCell, ParamValue};
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum SaveTarget {
    /// Refused with `Changed` when the file's bytes no longer match `binding.stamp`, unless they match
    /// `overwrite`, the `disk` stamp of the `Changed` the user agreed to overwrite.
    Bound { binding: FileBinding, overwrite: Option<FileStamp> },
    /// A path from the save dialog, which already asked before replacing a file. No stamp check. Refused with
    /// `OpenInAnotherNotebook` when it is the same file as one of `taken`, the paths the other notebooks are bound to.
    New { path: String, format: Option<FileFormat>, taken: Vec<String> },
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum FileReadError {
    NotFound,
    NotAFile,
    PermissionDenied,
    /// `offset` counts from the start of the file, BOM included.
    NotUtf8 {
        offset: u64,
    },
    TooLarge {
        bytes: u64,
        limit: u64,
    },
    Io {
        message: String,
    },
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum FileWriteError {
    /// The file changed on disk; nothing was written. `disk` is the stamp of what is there now.
    Changed {
        disk: FileStamp,
    },
    /// The folder the file goes in does not exist.
    NotFound,
    NotAFile,
    PermissionDenied,
    /// `path` is the other notebook's, which may name the file differently: a symlink, a hard link, another case.
    OpenInAnotherNotebook {
        path: String,
    },
    Io {
        message: String,
    },
}

/// A notebook as its file holds it. Only `notebook_file` reads or writes the file's text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NotebookText {
    /// Read: the file has no header and no cell marker, so it is one cell holding the whole file. Save: print the
    /// notebook that way while it still reads back the same, as one cell with nothing else to record.
    pub plain: bool,
    pub header: NotebookHeader,
    /// At least one when read.
    pub cells: Vec<NotebookCell>,
}

/// Names the database the notebook was on. A file never holds a host, a user, a password, or a connection id.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NotebookHeader {
    /// The connection's display name.
    pub connection: Option<String>,
    pub kind: Option<DatabaseKind>,
    pub database: Option<String>,
    /// The notebook's parameter values, one per name, in order.
    pub params: Vec<ParamValue>,
    /// Keys this build does not read, written back as they were.
    pub unknown: Vec<MetaPair>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NotebookCell {
    pub text: String,
    pub meta: CellMeta,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CellMeta {
    pub title: Option<String>,
    /// The schema the cell runs in, or the one a map cell draws.
    pub schema: Option<String>,
    /// The table a browse cell shows.
    pub table: Option<CellTable>,
    /// The cell commits by hand.
    pub manual: bool,
    /// The cell is a schema map, with no table, no manual mode, and no text.
    pub map: Option<MapCell>,
    #[serde(default)]
    pub charts: Vec<SavedChart>,
    /// Keys this build does not read, and known keys whose value it cannot, written back as they were.
    pub unknown: Vec<MetaPair>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SavedChart {
    pub index: u16,
    pub kind: ChartKind,
    pub x: Option<String>,
    pub y: String,
    pub visible: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum ChartKind {
    Bar,
    Line,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CellTable {
    pub schema: String,
    pub table: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MetaPair {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NotebookOpened {
    pub binding: FileBinding,
    /// The file's name.
    pub name: String,
    pub notebook: NotebookText,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NotebookSaved {
    pub binding: FileBinding,
    pub name: String,
    /// The file holds plain SQL, with no header and no cell marker.
    pub plain: bool,
}
