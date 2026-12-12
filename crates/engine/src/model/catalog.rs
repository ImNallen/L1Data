use super::{DatabaseKind, DatabaseRef, TypeCategory};
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    pub database_kind: DatabaseKind,
    pub db: DatabaseRef,
    pub version: u64,
    /// The first existing non-system entry of `current_schemas(false)` on this database's
    /// metadata session, else `public` when it exists, else the first non-system schema by name.
    /// `None` only when the database has no non-system schema. "Default only" in the schema
    /// picker means this.
    pub default_schema: Option<String>,
    /// Every schema except `pg_toast` and temp schemas, in name order. A system schema carries
    /// its relations and types only while the tree shows it, and never its functions, sequences,
    /// or synonyms.
    pub schemas: Vec<SchemaInfo>,
    /// By extension name. Empty on SQL Server, and no query runs there.
    pub extensions: Vec<ExtensionInfo>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SchemaInfo {
    pub name: String,
    /// `name` as SQL writes it, quoted only when it must be.
    pub quoted: String,
    /// `information_schema` or a `pg_` prefix, which Postgres reserves for its own schemas.
    pub system: bool,
    /// Tables, partitioned tables, and foreign tables, which the tree lists as tables. Counted by
    /// the schema query itself, so it is right for a system schema whose `relations` are not loaded.
    pub table_count: u32,
    pub relations: Vec<Relation>,
    pub functions: Vec<FunctionInfo>,
    /// User schemas only, by name. Includes identity and serial sequences.
    pub sequences: Vec<SequenceInfo>,
    /// Enums, domains, composites, and ranges in every loaded schema.
    /// Base and pseudo types too, when this schema's relations loaded.
    pub types: Vec<TypeInfo>,
    /// SQL Server only, by name. Empty on PostgreSQL, and no query runs there.
    pub synonyms: Vec<SynonymInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum RelKind {
    Table,
    PartitionedTable,
    View,
    MaterializedView,
    ForeignTable,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Relation {
    pub qualified_name: String,
    pub oid: u32,
    pub name: String,
    /// `name` as SQL writes it, quoted only when it must be.
    pub quoted: String,
    pub kind: RelKind,
    /// `None` when `reltuples = -1` (never analyzed).
    pub row_estimate: Option<i64>,
    /// In `attnum` order.
    pub columns: Vec<ColumnInfo>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ColumnInfo {
    pub writable: bool,
    pub attnum: i16,
    pub name: String,
    /// `name` as SQL writes it, quoted only when it must be.
    pub quoted: String,
    pub type_display: String,
    pub category: TypeCategory,
    pub not_null: bool,
    pub pk: bool,
    /// Part of any foreign key.
    pub fk: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FunctionInfo {
    pub oid: u32,
    pub name: String,
    /// `name` as a call writes it, quoted only when it must be.
    pub quoted: String,
    pub args: String,
    pub returns: String,
    pub kind: FnKind,
    pub insert_text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum FnKind {
    Function,
    Procedure,
    Aggregate,
    Window,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SequenceInfo {
    pub oid: u32,
    pub name: String,
    pub quoted: String,
    pub type_name: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TypeInfo {
    pub oid: u32,
    pub name: String,
    pub quoted: String,
    pub kind: TypeKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TypeField {
    pub name: String,
    pub type_name: String,
}

/// The facts a type row draws. PostgreSQL `typtype` letters stay in the loader.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum TypeKind {
    Enum {
        labels: Vec<String>,
    },
    Domain {
        base: String,
    },
    Composite {
        fields: Vec<TypeField>,
    },
    Range {
        subtype: String,
    },
    /// PostgreSQL `typtype` `b` or `p` in a system schema whose relations loaded.
    Builtin,
    /// SQL Server `CREATE TYPE name FROM ...`. `base` is `display()` of the system type.
    Alias {
        base: String,
        nullable: bool,
    },
    Table,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SynonymInfo {
    pub oid: u32,
    pub name: String,
    pub quoted: String,
    /// `sys.synonyms.base_object_name`, as stored. The row's detail.
    pub target: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionInfo {
    pub oid: u32,
    pub name: String,
    pub quoted: String,
    pub version: String,
}

/// What a table row shows past its columns, read by `relation_detail` when the row first opens.
/// It is not in `Catalog`, so a DDL refresh never scans constraints, indexes, and triggers.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RelationDetail {
    pub db: DatabaseRef,
    pub oid: u32,
    /// The catalog version the detail is at least as new as.
    pub catalog_version: u64,
    /// In `attnum` order.
    pub defaults: Vec<ColumnDefault>,
    /// Primary, then foreign, unique, and check, each by name.
    pub keys: Vec<KeyInfo>,
    pub referenced_by: Vec<IncomingKey>,
    /// Primary, then unique, then the rest, each by name.
    pub indexes: Vec<IndexInfo>,
    /// By name.
    pub triggers: Vec<TriggerInfo>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct IncomingKey {
    pub name: String,
    pub schema: String,
    pub table: String,
    pub columns: Vec<MapColumnPair>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MapColumnPair {
    pub source: String,
    pub target: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum MapError {
    Catalog { error: CatalogError },
    Gone,
    Stale,
    Failed { message: String },
}

/// One schema's tables, columns, and references at `catalog_version`. Tables and columns come from the catalog the
/// slot held at that version, and declared keys from one read under the same metadata lock. Every oid in `links`
/// names a table in `tables`, and every column a link names is in that table's `columns`.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SchemaMap {
    pub db: DatabaseRef,
    pub catalog_version: u64,
    /// The schema asked for, or the catalog's `default_schema` when the request named none.
    pub schema: String,
    /// The schema's tables in catalog order, then the other schemas' tables a declared key reaches, by schema and
    /// name. No views, and no partitions: each counts toward its top-most partitioned table's `partitions`.
    pub tables: Vec<SchemaMapTable>,
    /// Declared keys by constraint id, then inferred references by source table and column.
    pub links: Vec<SchemaMapLink>,
    /// More than `schema_map::KEY_LIMIT` declared keys touch the schema. The ones past it are not drawn.
    pub keys_truncated: bool,
    /// More than `schema_map::PARTITION_LIMIT` partitions touch the schema. The ones past it draw as tables.
    pub partitions_truncated: bool,
    /// Tables past `schema_map::TABLE_LIMIT`, left out with every link that touches them.
    pub omitted_tables: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SchemaMapTable {
    pub oid: u32,
    pub schema: String,
    pub name: String,
    pub kind: RelKind,
    /// `None` when never analyzed.
    pub row_estimate: Option<i64>,
    /// Partitions folded into this table at any depth. 0 on SQL Server.
    pub partitions: u32,
    /// In another schema, drawn because a declared key reaches it. Lists only its primary key and the columns its
    /// links name.
    pub external: bool,
    /// In `attnum` order.
    pub columns: Vec<SchemaMapColumn>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SchemaMapColumn {
    pub attnum: i16,
    pub name: String,
    pub type_display: String,
    pub category: TypeCategory,
    pub not_null: bool,
    pub pk: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum LinkBasis {
    /// A foreign key the server holds.
    Declared,
    /// No key is declared. The source column's name and type match the target's single-column primary key by the
    /// rules in `schema_map::infer`.
    Inferred,
}

/// A reference from `source` (the many side) to `target` (the one side).
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SchemaMapLink {
    /// Unique in the reply and stable across versions: `k<constraint id>` for a declared key, `i<source oid>.<attnum>`
    /// for an inferred one.
    pub id: String,
    pub basis: LinkBasis,
    /// The constraint's name. `None` when inferred.
    pub name: Option<String>,
    pub source: u32,
    pub target: u32,
    /// In constraint order. One pair when inferred.
    pub columns: Vec<MapColumnPair>,
    /// The server enforces the key on new rows. Always false when inferred.
    pub enabled: bool,
    /// The server has checked the existing rows. Always false when inferred.
    pub validated: bool,
}

/// An object the tree can script. `oid` is the catalog id of a relation, routine, sequence, type,
/// synonym, or extension. An index or trigger is named within its relation, as `RelationDetail` lists it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum ScriptTarget {
    Relation { oid: u32 },
    Routine { oid: u32 },
    Index { relation_oid: u32, name: String },
    Trigger { relation_oid: u32, name: String },
    Sequence { oid: u32 },
    Type { oid: u32 },
    Synonym { oid: u32 },
    Extension { oid: u32 },
}

/// The DDL that creates one object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ObjectScript {
    /// The tab title: the object's name and `.sql`.
    pub title: String,
    /// Starts with one `-- L1 Data could not script: ...` line per warning.
    pub text: String,
    /// The properties of the object that `text` does not recreate.
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ColumnDefault {
    pub column: String,
    pub value: DefaultValue,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum DefaultValue {
    /// `pg_get_expr` of the default, with the cast dropped from a lone literal: `'pending'`, `now()`.
    Expr { sql: String },
    /// `GENERATED ALWAYS` (`always`) or `BY DEFAULT AS IDENTITY`.
    Identity { always: bool },
    /// `GENERATED ALWAYS AS (sql) STORED`, or `VIRTUAL` on PG 18.
    Generated { sql: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct KeyInfo {
    pub name: String,
    /// In key order.
    pub columns: Vec<String>,
    pub kind: KeyKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum KeyKind {
    Primary,
    Unique,
    Foreign {
        ref_schema: String,
        ref_table: String,
        ref_columns: Vec<String>,
        on_delete: FkAction,
        on_update: FkAction,
    },
    /// `definition` is `pg_get_constraintdef`: `CHECK ((qty > 0))`.
    Check {
        definition: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum FkAction {
    NoAction,
    Restrict,
    Cascade,
    SetNull,
    SetDefault,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct IndexInfo {
    pub name: String,
    /// `pg_am.amname`: btree, hash, gin, gist, brin.
    pub method: String,
    pub unique: bool,
    pub primary: bool,
    /// False while `CREATE INDEX CONCURRENTLY` builds it or after that failed.
    pub valid: bool,
    /// The key list cut from `pg_get_indexdef`: `(created_at DESC)`, `(a) INCLUDE (b)`.
    pub keys: String,
    /// The predicate of a partial index, without redundant parentheses: `status <> 'paid'::text`.
    pub predicate: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TriggerInfo {
    pub name: String,
    pub timing: TriggerTiming,
    /// In INSERT, UPDATE, DELETE, TRUNCATE order.
    pub events: Vec<TriggerEvent>,
    pub per_row: bool,
    pub enabled: bool,
    pub implementation: TriggerImplementation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum TriggerImplementation {
    Function { name: String },
    SqlModule { definition: Option<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum TriggerTiming {
    Before,
    After,
    InsteadOf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum TriggerEvent {
    Insert,
    Update,
    Delete,
    Truncate,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum CatalogError {
    NotConnected,
    /// Not in `pg_database` as last read.
    UnknownDatabase {
        database: String,
    },
    /// Neither the home database, a shown database, nor the database of a console. Consoles get
    /// their catalog through the console path, so a frontend bug cannot open a session per database.
    NotShown {
        database: String,
    },
    /// The metadata session or the load failed. `CatalogStatus::Failed` carries the same message.
    Failed {
        message: String,
    },
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum DetailError {
    Catalog {
        error: CatalogError,
    },
    /// The object was dropped after the catalog the caller holds was read.
    Gone,
    Failed {
        message: String,
    },
}

/// One edit to a connection's stored view, sent by the pickers. Each is an intent that the engine
/// resolves against its own current database list and catalogs, so two quick clicks cannot lose
/// an update the way a selection computed from a stale snapshot would. Every edit is idempotent.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum ViewEdit {
    Databases {
        preset: Preset,
    },
    /// One checkbox of the database picker. Showing a database whose stored schema selection
    /// resolves to no schema resets that selection to `DefaultOnly`.
    Database {
        name: String,
        shown: bool,
    },
    ShowSystemDatabases {
        show: bool,
    },
    Schemas {
        database: String,
        preset: Preset,
    },
    /// One checkbox of the schema picker.
    Schema {
        database: String,
        name: String,
        shown: bool,
    },
    ShowSystemSchemas {
        database: String,
        show: bool,
    },
}

/// The quick actions of a picker. `None` is an explicit empty selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Type)]
pub enum Preset {
    All,
    DefaultOnly,
    None,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum CountError {
    NotConnected,
    Failed { message: String },
}
